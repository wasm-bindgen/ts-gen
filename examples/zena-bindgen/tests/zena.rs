//! Tests for `zena-bindgen`.
//!
//! Every `.tw` in `tests/fixtures/` here and in ts-gen's `tests/lower/`
//! (the producer's snapshots) generates bindings compared against
//! `tests/snapshots/<name>.zena`.
//!
//! The import check compiles each fixture's bindings with `--probe`, or its
//! `<name>.main.zena` against them, and requires the `@external`
//! declarations, the compiled module's imports and the IR's imports to
//! agree: every non-generic member not skipped is declared and imported
//! under its key with exactly its layout's core type, and every generic
//! instantiation the module imports has the type its key's type arguments
//! give. `workers_types` does the same for the producer's IR of
//! `workers/workers-types-5.20261030.1/index.d.ts`.
//!
//! Compiling needs the Zena compiler with the `tw` option on `@external`:
//! `ZENA` is its `zena-cli` binary and `ZENA_REPO_ROOT` its checkout. Node
//! 26 must be the `node` on `PATH`. Without `ZENA` the compile steps are
//! skipped locally, and fail under `CI` unless `TSGEN_SKIP_ZENA` is set.
//!
//! `errors_reach_the_caller` runs a fixture's exports in node, through
//! its entry module and bridge (`run_fixture`).
//!
//! `zena_worker` and `zena_worker_workerd` run `examples/zena-bindgen/example` in
//! node and in workerd (`WORKERD`, else the `workerd` on `PATH`) against
//! the tours beside it, `tour.node.txt` and `tour.workerd.txt`. Without a
//! workerd the second is skipped locally, and fails under `CI`.
//!
//! To update snapshots:
//!
//! ```sh
//! BLESS=1 cargo test -p zena-bindgen
//! ```

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::process::Command;

use ts_gen_abi::ir::{Decl, FnType, Ir, Meta, Type};
use ts_gen_abi::key::{Keyed, Role};
use ts_gen_abi::layout::{Def, FuncType, Heap, Layouts, RefType, Storage, ValType};
use ts_gen_abi::resolve::Context;
use wasmparser::{
    AbstractHeapType, CompositeInnerType, HeapType, Parser, Payload, StorageType, SubType, TypeRef,
};

fn crate_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn repo_root() -> PathBuf {
    crate_root().join("../..")
}

fn fixtures() -> Vec<(String, PathBuf)> {
    let mut out = Vec::new();
    for dir in [
        crate_root().join("tests/fixtures"),
        repo_root().join("tests/lower"),
    ] {
        let mut paths: Vec<PathBuf> = std::fs::read_dir(&dir)
            .unwrap()
            .map(|e| e.unwrap().path())
            .filter(|p| p.extension().is_some_and(|e| e == "tw"))
            .collect();
        paths.sort();
        for p in paths {
            let name = p.file_stem().unwrap().to_string_lossy().into_owned();
            out.push((name, p));
        }
    }
    out
}

/// The libs an IR resolves against: `std`, as `./std.zena`.
fn libs(ir: &Ir) -> Vec<Ir> {
    ir.with
        .iter()
        .map(|name| {
            assert_eq!(name, "std", "no lib `{name}`");
            read_ir(&repo_root().join("abi/std.tw"))
        })
        .collect()
}

fn generate(ir: &Ir, libs: &[Ir], opts: &zena_bindgen::Options) -> zena_bindgen::Output {
    let libs: Vec<zena_bindgen::Lib> = libs
        .iter()
        .map(|l| zena_bindgen::Lib {
            ir: l,
            module: format!("./{}.zena", l.lib.as_deref().unwrap()),
        })
        .collect();
    zena_bindgen::generate_with(ir, &libs, opts).unwrap()
}

/// Writes each lib's bindings into `dir`, where the IR's import them.
fn write_libs(libs: &[Ir], dir: &Path) {
    for l in libs {
        let out = zena_bindgen::generate(l, &zena_bindgen::Options::default()).unwrap();
        let name = l.lib.as_deref().unwrap();
        std::fs::write(dir.join(format!("{name}.zena")), out.zena).unwrap();
    }
}

fn read_ir(path: &Path) -> Ir {
    let src = std::fs::read_to_string(path).unwrap();
    ts_gen_abi::text::parse(&src).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

fn bless() -> bool {
    std::env::var("BLESS").is_ok_and(|v| v == "1" || v == "true")
}

fn assert_snapshot(path: &Path, actual: &str) {
    if bless() {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, actual).unwrap();
        return;
    }
    assert_same(path, actual);
}

fn assert_same(path: &Path, actual: &str) {
    let expected = std::fs::read_to_string(path).unwrap_or_else(|_| {
        panic!(
            "{} is missing; run `BLESS=1 cargo test -p zena-bindgen`",
            path.display()
        )
    });
    if expected == actual {
        return;
    }
    use similar::{ChangeTag, TextDiff};
    let diff = TextDiff::from_lines(expected.as_str(), actual);
    let mut out = String::new();
    for group in diff.grouped_ops(3) {
        for op in group {
            for c in diff.iter_changes(&op) {
                let sign = match c.tag() {
                    ChangeTag::Delete => "-",
                    ChangeTag::Insert => "+",
                    ChangeTag::Equal => " ",
                };
                out.push_str(&format!("{sign}{c}"));
            }
        }
        out.push_str("...\n");
    }
    panic!(
        "{} differs; run `BLESS=1 cargo test -p zena-bindgen`\n{out}",
        path.display()
    );
}

#[test]
fn snapshots() {
    let opts = |name: &str| zena_bindgen::Options {
        entry: Some(zena_bindgen::Entry {
            bindings: format!("./{name}.zena"),
            app: "./app.zena".into(),
        }),
        ..Default::default()
    };
    for (name, path) in fixtures() {
        let ir = read_ir(&path);
        let out = generate(&ir, &libs(&ir), &opts(&name));
        assert_snapshot(
            &crate_root().join(format!("tests/snapshots/{name}.zena")),
            &out.zena,
        );
        let entry = crate_root().join(format!("tests/snapshots/{name}.entry.zena"));
        match &out.entry {
            Some(e) if e.contains("@export") => assert_snapshot(&entry, e),
            _ => assert!(!entry.exists(), "{} has no exports", entry.display()),
        }
    }
}

/// A function in a payload enum crosses as one alone does: the language's
/// as its handle, through a trampoline, and JS's as a wrapper that calls it.
#[test]
fn fn_payloads() {
    let ir = read_ir(&crate_root().join("tests/fixtures/fn-payloads.tw"));
    let out = generate(&ir, &[], &zena_bindgen::Options::default());
    assert_eq!(out.skipped, [], "fn-payloads skips members");
    assert!(out
        .zena
        .contains("case ListenerFunction(value: (a0: Event) => void)"));
}

/// An arm named by a number keeps its sign and its point in its variant
/// class, and two arms spelt as one identifier are numbered.
#[test]
fn number_arms_are_told_apart() {
    let ir = "ir 1;\nenum Open { 200; -1; 1; 0.5; 1e-7; @fallback Other(F64); }\n\
              enum Alike { @js(\"a\") _0; 0; @js(\"b\") _Neg1; -1; }\n\
              open(): Open;\nalike(): Alike;\n";
    let ir = ts_gen_abi::text::parse(ir).unwrap();
    let out = generate(&ir, &[], &zena_bindgen::Options::default());
    assert_eq!(out.skipped, [], "skips members");
    for line in [
        "  case Open_200\n",
        "  case Open_Neg1\n",
        "  case Open_1\n",
        "  case Open_0_5\n",
        "  case Open_1eNeg7\n",
        "export enum Alike {\n  _0 = 1,\n  _02 = 2,\n  _Neg1 = 3,\n  _Neg12 = 4,\n}",
    ] {
        assert!(
            out.zena.contains(line),
            "no `{}` in:\n{}",
            line.trim(),
            out.zena
        );
    }
}

/// A type argument stays typed: an enum, a future or a box over type
/// parameters is its handle class, never the `externref` of `Any`.
#[test]
fn type_arguments_are_typed() {
    let ir = read_ir(&crate_root().join("tests/fixtures/type-args.tw"));
    let out = generate(&ir, &[], &zena_bindgen::Options::default());
    assert_eq!(out.skipped, [], "type-args skips members");
    for member in [
        "  entries(): List<EntryBox> {",
        "  maybe(): List<EntryBox | null> {",
        "  pending(): List<FutureBox<String>> {",
        "  entries(): List<Tuple2<K, V>> {",
        "  indexed(): List<Tuple2<f64, V>> {",
        "  rows(): List<ArrBox<V>> {",
    ] {
        assert!(out.zena.contains(member), "no `{}`", member.trim());
    }
}

/// Takes `@feature` and `@deprecated` off every declaration, member and arm.
fn unstate(items: &mut [Decl]) {
    fn meta(m: &mut Meta) {
        m.attrs.feature.clear();
        m.attrs.deprecated = None;
    }
    for d in items {
        match d {
            Decl::Namespace(n) => {
                meta(&mut n.meta);
                unstate(&mut n.items);
            }
            Decl::Module(m) => {
                meta(&mut m.meta);
                unstate(&mut m.items);
            }
            Decl::Class(c) => {
                meta(&mut c.meta);
                c.members.iter_mut().for_each(|m| meta(&mut m.meta));
            }
            Decl::Enum(e) => {
                meta(&mut e.meta);
                e.arms.iter_mut().for_each(|a| meta(&mut a.meta));
                e.members.iter_mut().for_each(|m| meta(&mut m.meta));
            }
            Decl::Member(m) => meta(&mut m.meta),
            Decl::Alias(a) => meta(&mut a.meta),
        }
    }
}

/// `@feature` and `@deprecated` state no ABI. With them on every
/// declaration, member and arm, the bindings are those of the IR without
/// them, and the doc comment of each deprecated declaration that has one
/// in Zena ends in its `@deprecated` tag: no feature is read.
#[test]
fn deprecated_is_a_doc_tag() {
    let mut ir = read_ir(&crate_root().join("tests/fixtures/deprecated.tw"));
    let stated = generate(&ir, &[], &zena_bindgen::Options::default());
    assert_eq!(stated.skipped, [], "deprecated skips members");
    unstate(&mut ir.items);
    let printed = ts_gen_abi::text::print(&ir);
    assert!(!printed.contains("@feature") && !printed.contains("@deprecated"));
    let bare = generate(&ir, &[], &zena_bindgen::Options::default());
    assert!(!bare.zena.contains("@deprecated"));
    let diff = similar::TextDiff::from_lines(bare.zena.as_str(), stated.zena.as_str());
    for c in diff.iter_all_changes() {
        let line = c.value().trim();
        match c.tag() {
            similar::ChangeTag::Equal => {}
            similar::ChangeTag::Delete => panic!("`{line}` is only in the bindings without"),
            // A note of several lines is as many of the comment's.
            similar::ChangeTag::Insert => assert!(
                ["/**", "*", "*/"].contains(&line) || line.starts_with("* "),
                "`{line}` is no doc comment's"
            ),
        }
    }
    for tagged in [
        "/**\n * A database.\n *\n * @deprecated Use `Store`.\n */\nexport extension class Database ",
        "/**\n * @deprecated\n */\nexport extension class Statement ",
        "  /**\n   * @deprecated\n   */\n  new(name: String)",
        "  /**\n   * Runs a query.\n   *\n   * @deprecated Use `prepare` and `run`.\n   */\n  exec(",
        "  /**\n   * @deprecated Pass the queries as one list.\n   */\n  batch(first: String, ",
        "  /**\n   * @deprecated Use `label`.\n   */\n  name: String {",
        "  /**\n   * @deprecated Use the constructor.\n   */\n  static open(",
        "/**\n * @deprecated Use `Level`.\n */\nexport enum Mode {",
        "  /**\n   * @deprecated Use `Write`.\n   */\n  Read = 1,",
        "  /**\n   * @deprecated Use `High`.\n   */\n  Low = 1,",
        "/**\n * @deprecated Use `str`.\n */\nexport sealed class Value {",
        "  /**\n   * @deprecated Use `Text`.\n   */\n  case ValueNumber(",
        "/**\n * @deprecated Use `new Database`.\n */\nexport function open(",
        "/**\n * @deprecated\n */\nexport function version(",
        "/**\n * @deprecated Use `write`:\n * \tit takes a \"$value\" too.\n */\nexport function flush(",
        // A constant, where it is a static field and where it is a `let`.
        "  /**\n   * The most it holds.\n   *\n   * @deprecated Use `size`.\n   */\n  static MAX_SIZE: u32 = 1024;",
        "  /**\n   * @deprecated\n   */\n  static PAGES: u16 = 16;\n  static PAGE_SIZE: u16 = 4096;",
        "/**\n * @deprecated Lines wrap.\n */\nexport let Tools_WIDTH: u8 = 80;\n\nexport let Tools_INDENT: u8 = 2;",
        "/**\n * @deprecated Count the arms.\n */\nexport let Mode_MODES: u8 = 2;",
        "/**\n * The revision.\n *\n * @deprecated Use `version`.\n */\nexport let REVISION: f64 = 3.0;",
        "/**\n * @deprecated\n */\nexport let EPOCH: i32 = -1;",
    ] {
        assert!(stated.zena.contains(tagged), "no `{tagged}`");
    }
    // A setter has no doc comment, and the batch that isn't deprecated no tag.
    assert!(!stated.zena.contains("A label is fixed."));
    assert!(stated.zena.contains("  }\n  batch(queries: "));

    // A doc that has the tag keeps its own.
    let ir =
        "ir 1;\n/// Old.\n/// @deprecated Use `g`.\n@deprecated(\"Use `g`, not this.\")\nf();\n";
    let ir = ts_gen_abi::text::parse(ir).unwrap();
    let out = generate(&ir, &[], &zena_bindgen::Options::default());
    assert!(out
        .zena
        .contains("/**\n * Old.\n * @deprecated Use `g`.\n */\nexport function f("));
}

/// A class's superclass is the class it extends, and each interface it
/// implements is a method that views it as one: a cast, or the
/// interface's `__wrap` where it is at the class's type parameter. A
/// subclass has its superclass's, and the interfaces' members are the
/// class's own.
#[test]
fn implemented_interfaces_are_views() {
    let ir = read_ir(&crate_root().join("tests/fixtures/implements.tw"));
    let out = generate(&ir, &[], &zena_bindgen::Options::default());
    assert_eq!(out.skipped, [], "implements skips members");
    for text in [
        "export extension class Window extends EventTarget {",
        "  asAnimationFrameProvider(): AnimationFrameProvider {\n    return this as AnimationFrameProvider;\n  }",
        "  asGlobalEventHandlers(): GlobalEventHandlers {\n    return this as GlobalEventHandlers;\n  }",
        "    return __Window_requestAnimationFrame((this as externref), (callback as anyref));",
        "export extension class Frame extends Window {",
        "  asSource(): Source<String> {\n    return this as Source<String>;\n  }",
        "export extension class Reader<T> on externref {",
        "  asSource(): Source<T> {\n    return new Source<T>.__wrap(this as externref);\n  }",
        "export extension class Source<T> on externref {\n  new __wrap(value: externref) : super(value);",
    ] {
        assert!(out.zena.contains(text), "no `{text}` in:\n{}", out.zena);
    }
    let views = out.zena.matches("  asGlobalEventHandlers()").count();
    assert_eq!(views, 1, "`Frame` declares the view it inherits");
}

/// A `type interface` binds nothing: it is a class with no member where
/// a type argument names it, and no declaration where none does, but in a
/// lib's bindings. A member keyed over one reads erased, as it did.
#[test]
fn type_interfaces_bind_nothing() {
    let src = "ir 1;\nclass Event {}\nclass CloseEvent extends Event {}\n\
               interface Record<V> { @js(index) at(key: str): V?; }\n\
               type interface SocketEventMap { get close(): CloseEvent; get open(): Event; }\n\
               type interface SignalMap { get halt(): Event; }\n\
               class EventTarget<M: Record<Event> = Record<Event>> {\n\
               addEventListener<K in keyof M>(type: K, handler: fn(M[K] = Event));\n}\n\
               class Socket extends EventTarget<SocketEventMap> { new(url: str); }\n\
               listen<K in keyof SignalMap>(type: K, handler: fn(SignalMap[K] = Event));\n";
    let mut ir = ts_gen_abi::text::parse(src).unwrap();
    ts_gen_abi::validate::validate(&ir).unwrap();
    let out = generate(&ir, &[], &zena_bindgen::Options::default());
    assert_eq!(out.skipped, [], "skips members");
    for text in [
        "export extension class SocketEventMap on externref {\n}\n",
        "export extension class Socket extends EventTarget<SocketEventMap> {",
        "@external(\"tw:js/global\", \"EventTarget#addEventListener<{M},str>(K,fn(M[K]))\", \"tw\")",
        "  addEventListener(type_: String, handler: (a0: Event) => void): void {",
        "@external(\"tw:js/global\", \"listen(K,fn(SignalMap[K]))\", \"tw\")",
        "export function listen(type_: String, handler: (a0: Event) => void): void {",
    ] {
        assert!(out.zena.contains(text), "no `{text}` in:\n{}", out.zena);
    }
    for text in ["SocketEventMap#", "__SocketEventMap", "class SignalMap"] {
        assert!(!out.zena.contains(text), "`{text}` in:\n{}", out.zena);
    }
    ir.lib = Some("maps".into());
    let lib = generate(&ir, &[], &zena_bindgen::Options::default());
    let unnamed = "export extension class SignalMap on externref {\n}\n";
    assert!(
        lib.zena.contains(unnamed),
        "no `{unnamed}` in:\n{}",
        lib.zena
    );
}

/// A lib's bindings carry the `err` tag class and the tw loop, and the
/// bindings over it import them: a module has one of each.
#[test]
fn lib_runtime() {
    let ir = read_ir(&repo_root().join("tests/lower/with-std.tw"));
    let libs = libs(&ir);
    let std = zena_bindgen::generate(&libs[0], &zena_bindgen::Options::default()).unwrap();
    let out = generate(&ir, &libs, &zena_bindgen::Options::default());
    for own in [
        "@external(\"tw:tag\", \"err\", \"tw\")",
        "@export(\"tw:future/wake\")",
        "@export(\"tw:loop/tick\")",
        "function __tw_entered()",
    ] {
        assert!(std.zena.contains(own), "std has no `{own}`");
        assert!(!out.zena.contains(own), "with-std has its own `{own}`");
    }
    let import = out
        .zena
        .lines()
        .find(|l| l.ends_with("from \"./std.zena\";"))
        .expect("with-std imports from std");
    for name in ["ErrException", "__tw_await"] {
        assert!(import.contains(name), "`{name}` isn't in `{import}`");
    }
}

/// A lib's payload enum is decoded and encoded with the lib's case
/// classes, imported beside it: under an alias where the IR declares the
/// name, and never declared again.
#[test]
fn lib_enum_cases_are_imported() {
    let ir = read_ir(&crate_root().join("tests/fixtures/lib-enums.tw"));
    let libs = libs(&ir);
    let std = zena_bindgen::generate(&libs[0], &zena_bindgen::Options::default()).unwrap();
    let out = generate(&ir, &libs, &zena_bindgen::Options::default());
    assert_eq!(out.skipped, [], "lib-enums skips members");
    let import = out
        .zena
        .lines()
        .find(|l| l.ends_with("from \"./std.zena\";"))
        .expect("lib-enums imports from std");
    let imported: Vec<&str> = import
        .trim_start_matches("import { ")
        .split(" }")
        .next()
        .unwrap()
        .split(", ")
        .collect();
    for (case, local, used) in [
        (
            "IteratorResultIteratorReturnResult",
            "IteratorResultIteratorReturnResult",
            "return new IteratorResultIteratorReturnResult(",
        ),
        (
            "IteratorResultIteratorYieldResult",
            "IteratorResultIteratorYieldResult",
            "return new IteratorResultIteratorYieldResult(",
        ),
        ("DateValueF64", "DateValueF64", "if (v is DateValueF64)"),
        (
            "DateValueDate",
            "DateValueDate2",
            "if (v is DateValueDate2)",
        ),
    ] {
        assert!(
            std.zena.contains(&format!("\n  case {case}(")),
            "std has no `{case}`"
        );
        let name = if case == local {
            case.to_string()
        } else {
            format!("{case} as {local}")
        };
        assert!(
            imported.contains(&name.as_str()),
            "no `{name}` in `{import}`"
        );
        assert!(out.zena.contains(used), "no `{used}` in:\n{}", out.zena);
    }
    assert!(
        !out.zena.contains("export sealed class"),
        "lib-enums declares a lib's enum"
    );
}

/// The Zena compiler and its checkout, or `None` to skip.
fn zena() -> Option<(PathBuf, PathBuf)> {
    if std::env::var_os("TSGEN_SKIP_ZENA").is_some() {
        eprintln!("TSGEN_SKIP_ZENA is set, skipping the Zena compile");
        return None;
    }
    let Ok(cli) = std::env::var("ZENA") else {
        assert!(
            std::env::var_os("CI").is_none(),
            "ZENA must name a zena-cli under CI"
        );
        eprintln!("ZENA not set, skipping the Zena compile");
        return None;
    };
    let cli = PathBuf::from(cli);
    let root = std::env::var("ZENA_REPO_ROOT")
        .map(PathBuf::from)
        .unwrap_or_else(|_| {
            cli.parent()
                .and_then(Path::parent)
                .and_then(Path::parent)
                .unwrap()
                .to_path_buf()
        });
    Some((cli, root))
}

struct TempDir(PathBuf);

impl TempDir {
    fn new(name: &str) -> TempDir {
        let dir = std::env::temp_dir().join(format!("zena-bindgen-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        TempDir(dir)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Whether an `@external` name has placeholders, beside the `{{` and `}}`
/// that stand for braces.
fn is_template(name: &str) -> bool {
    name.replace("{{", "").replace("}}", "").contains('{')
}

fn compile(zena: &(PathBuf, PathBuf), entry: &Path, out: &Path) -> Vec<u8> {
    let o = Command::new(&zena.0)
        .arg("build")
        .arg(entry)
        .args(["-t", "js", "-o"])
        .arg(out)
        .env("ZENA_REPO_ROOT", &zena.1)
        .output()
        .expect("zena-cli runs");
    assert!(
        o.status.success() && out.exists(),
        "{} did not compile:\n{}{}",
        entry.display(),
        String::from_utf8_lossy(&o.stdout),
        String::from_utf8_lossy(&o.stderr)
    );
    std::fs::read(out).unwrap()
}

/// What one fixture's check covered.
#[derive(Default, Debug)]
struct Coverage {
    imports: usize,
    generic: usize,
    skipped: usize,
}

/// Generates, compiles and checks the imports of one IR. `main` is a Zena
/// entry importing the bindings as `./<name>.zena`; without one the
/// bindings are compiled with their probes.
fn check_imports(zena: &(PathBuf, PathBuf), name: &str, ir: &Ir, main: Option<&Path>) -> Coverage {
    let dir = TempDir::new(&format!(
        "{name}{}",
        if main.is_some() { "-main" } else { "" }
    ));
    let libs = libs(ir);
    write_libs(&libs, &dir.0);
    let out = generate(
        ir,
        &libs,
        &zena_bindgen::Options {
            probe: main.is_none(),
            ..Default::default()
        },
    );
    let bindings = dir.0.join(format!("{name}.zena"));
    std::fs::write(&bindings, &out.zena).unwrap();
    let entry = match main {
        Some(m) => {
            let e = dir.0.join(format!("{name}.main.zena"));
            std::fs::copy(m, &e).unwrap();
            e
        }
        None => bindings.clone(),
    };
    let wasm = compile(zena, &entry, &dir.0.join(format!("{name}.wasm")));

    let profile = zena_bindgen::profile();
    let lib_irs: Vec<&Ir> = libs.iter().collect();
    let layouts = Layouts::with_libs(ir, &lib_irs, &profile);
    let members = layouts.keys.members();
    let skipped: BTreeSet<&str> = out.skipped.iter().map(|s| s.key.as_str()).collect();
    let mut expected: BTreeMap<(String, String), FuncType> = BTreeMap::new();
    let mut generic: Vec<(&Keyed, String, String, Option<Vec<Type>>)> = Vec::new();
    // What bindings may import: the arm variants of enum parameters,
    // and a generic member under its erased key.
    let mut optional: BTreeMap<(String, String), FuncType> = BTreeMap::new();
    let mut modules = BTreeSet::new();
    // Each member that has variants, by its keys: one of them is imported.
    let mut alternatives: Vec<Vec<(String, String)>> = Vec::new();
    for k in &members {
        let Role::Import(module) = &k.role else {
            continue;
        };
        modules.insert(module.clone());
        let mut keys = Vec::new();
        let variants = ts_gen_abi::union::variants(&layouts.keys, k);
        for (key, tys) in &variants {
            if let Ok(sig) = layouts.member_as(k, &[], Some(tys)) {
                optional.insert((module.clone(), key.clone()), sig.core());
                keys.push((module.clone(), key.clone()));
            }
        }
        if skipped.contains(k.key.as_str()) {
            continue;
        }
        let tparams: Vec<&str> = k
            .class()
            .into_iter()
            .flat_map(|c| &c.tparams)
            .chain(&k.member.tparams)
            // A key parameter is erased with its member, which keeps its key.
            .filter(|p| !matches!(p.bound, Some(ts_gen_abi::ir::Bound::KeyOf(_))))
            .map(|p| p.name.as_str())
            .collect();
        if tparams.is_empty() && !keys.is_empty() {
            // A member whose enum the program never holds is imported by
            // its variants alone.
            if let Ok(sig) = layouts.member(k, &[]) {
                optional.insert((module.clone(), k.key.clone()), sig.core());
            }
            keys.push((module.clone(), k.key.clone()));
            alternatives.push(keys);
        } else if tparams.is_empty() {
            let sig = layouts.member(k, &[]).unwrap();
            expected.insert((module.clone(), k.key.clone()), sig.core());
        } else {
            if let Ok(sig) = layouts.member(k, &[]) {
                optional.insert((module.clone(), k.key.clone()), sig.core());
            }
            let (prefix, suffix) = split_key(&k.key);
            generic.push((k, prefix, suffix, None));
            // Its variants are instantiated as it is.
            for (key, tys) in variants {
                let (prefix, suffix) = split_key(&key);
                generic.push((k, prefix, suffix, Some(tys)));
            }
        }
    }

    let declared: BTreeSet<(String, String)> = externals(&out.zena)
        .into_iter()
        // The runtime's protocol imports aren't members'.
        .filter(|(m, n)| modules.contains(m) && !is_template(n))
        .map(|(m, n)| (m, n.replace("{{", "{").replace("}}", "}")))
        // Nor are a generic member's instantiations, checked below.
        .filter(|(_, n)| !generic.iter().any(|(_, p, s, _)| instantiates(n, p, s)))
        // A member whose key another's variant derives is still expected.
        .filter(|k| !optional.contains_key(k) || expected.contains_key(k))
        .collect();
    let want: BTreeSet<(String, String)> = expected.keys().cloned().collect();
    assert_eq!(
        declared, want,
        "{name}: the declared externals aren't the IR's imports less those skipped"
    );
    let all: BTreeSet<(String, String)> = externals(&out.zena)
        .into_iter()
        .map(|(m, n)| (m, n.replace("{{", "{").replace("}}", "}")))
        .collect();
    for keys in &alternatives {
        assert!(
            keys.iter().any(|k| all.contains(k)),
            "{name}: none of {keys:?} is declared"
        );
    }

    let mut cov = Coverage {
        skipped: out.skipped.len(),
        ..Coverage::default()
    };
    let mut seen = BTreeSet::new();
    for (module, field, ty) in imports(&wasm) {
        if module == "tw:call" {
            let sig = layouts
                .call_import(&fn_type(&field), &Context::default())
                .unwrap_or_else(|e| panic!("{name}: `tw:call` `{field}`: {e}"));
            assert_eq!(
                ty,
                sig.core(),
                "{name}: `tw:call` `{field}` has the wrong type"
            );
            continue;
        }
        if module == "tw:future" {
            let arg = |p: &str| field.strip_prefix(p)?.strip_suffix('>');
            let cx = Context::default();
            let sig = if let Some(s) = arg("get<") {
                let (t, e) = ts_gen_abi::protocol::split_future_subject(s);
                layouts.future_get(
                    &ts_gen_abi::text::parse_type(t).unwrap(),
                    &ts_gen_abi::ir::Path::new(vec![e.to_string()]),
                    &cx,
                )
            } else if let Some(t) = arg("resolve<") {
                layouts.future_resolve(&ts_gen_abi::text::parse_type(t).unwrap(), &cx)
            } else if let Some(e) = arg("error<") {
                layouts.future_error(&ts_gen_abi::ir::Path::new(vec![e.to_string()]), &cx)
            } else if let Some(e) = arg("reject<") {
                layouts.future_reject(&ts_gen_abi::ir::Path::new(vec![e.to_string()]), &cx)
            } else {
                continue;
            };
            let sig = sig.unwrap_or_else(|e| panic!("{name}: `tw:future` `{field}`: {e}"));
            assert_eq!(
                ty,
                sig.core(),
                "{name}: `tw:future` `{field}` has the wrong type"
            );
            continue;
        }
        if module == "tw:loop" {
            continue;
        }
        if module == "tw:unbox" {
            let t = ts_gen_abi::text::parse_type(&field).unwrap();
            let sig = layouts
                .unbox(&t, &Context::default())
                .unwrap_or_else(|e| panic!("{name}: `tw:unbox` `{field}`: {e}"));
            assert_eq!(
                ty,
                sig.core(),
                "{name}: `tw:unbox` `{field}` has the wrong type"
            );
            continue;
        }
        if module == "tw:is" {
            assert_eq!(Some(ty), layouts.fixed_op(Some(&module), &field));
            continue;
        }
        if !modules.contains(&module) {
            assert!(
                !module.starts_with("tw:"),
                "{name}: `{module}` `{field}` is no IR import"
            );
            continue;
        }
        let key = (module.clone(), field.clone());
        if let Some(want) = expected.get(&key) {
            assert_eq!(&ty, want, "{name}: `{field}` has the wrong type");
            seen.insert(key);
            cov.imports += 1;
            continue;
        }
        if let Some(want) = optional.get(&key) {
            assert_eq!(&ty, want, "{name}: `{field}` has the wrong type");
            continue;
        }
        let found = generic.iter().find_map(|(k, prefix, suffix, tys)| {
            let args = field
                .strip_prefix(prefix.as_str())?
                .strip_suffix(suffix.as_str())?;
            let args = args.strip_prefix('<')?.strip_suffix('>')?;
            Some((k, args, tys))
        });
        let Some((k, args, tys)) = found else {
            panic!("{name}: `{field}` from `{module}` is no member's import");
        };
        let targs: Vec<Type> = split_args(args)
            .iter()
            .map(|a| ts_gen_abi::text::parse_type(a).unwrap())
            .collect();
        let sig = layouts
            .member_as(k, &targs, tys.as_deref())
            .unwrap_or_else(|e| panic!("{name}: `{field}`: {e}"));
        assert_eq!(ty, sig.core(), "{name}: `{field}` has the wrong type");
        cov.generic += 1;
    }
    for (export, ty) in exports(&wasm, |e| e.starts_with("tw:call:")) {
        let Some(f) = export.strip_prefix("tw:call:") else {
            continue;
        };
        let sig = layouts
            .trampoline(&fn_type(f), &Context::default())
            .unwrap_or_else(|e| panic!("{name}: `{export}`: {e}"));
        assert_eq!(ty, sig.core(), "{name}: `{export}` has the wrong type");
    }
    if main.is_none() {
        let missing: Vec<&(String, String)> =
            expected.keys().filter(|k| !seen.contains(*k)).collect();
        assert!(missing.is_empty(), "{name}: not imported: {missing:?}");
    }
    cov
}

fn instantiates(name: &str, prefix: &str, suffix: &str) -> bool {
    name.strip_prefix(prefix)
        .and_then(|n| n.strip_suffix(suffix))
        .is_some_and(|args| args.starts_with('<') && args.ends_with('>'))
}

/// A key's text before and after its type argument list.
fn split_key(key: &str) -> (String, String) {
    let open = key.find('(').unwrap();
    (key[..open].to_string(), key[open..].to_string())
}

fn split_args(s: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut depth = 0;
    let mut cur = String::new();
    for c in s.chars() {
        match c {
            '<' | '(' => depth += 1,
            '>' | ')' => depth -= 1,
            ',' if depth == 0 => {
                out.push(std::mem::take(&mut cur));
                continue;
            }
            _ => {}
        }
        cur.push(c);
    }
    out.push(cur);
    out
}

/// The `@external(module, name, "tw")` pairs of generated bindings.
fn externals(zena: &str) -> Vec<(String, String)> {
    zena.lines()
        .filter_map(|l| l.strip_prefix("@external("))
        .map(|l| {
            let strings = zena_strings(l);
            (strings[0].clone(), strings[1].clone())
        })
        .collect()
}

fn zena_strings(s: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut chars = s.chars();
    while let Some(c) = chars.next() {
        if c != '"' {
            continue;
        }
        let mut v = String::new();
        while let Some(c) = chars.next() {
            match c {
                '\\' => v.extend(chars.next()),
                '"' => break,
                c => v.push(c),
            }
        }
        out.push(v);
    }
    out
}

/// A compiled module's function imports, with GC types resolved
/// structurally. A GC definition must be a final singleton rec group, as
/// the bridge's are, for the types to be the same across the link.
fn imports(wasm: &[u8]) -> Vec<(String, String, FuncType)> {
    let mut types: Vec<SubType> = Vec::new();
    let mut alone: Vec<bool> = Vec::new();
    let mut raw = Vec::new();
    for payload in Parser::new(0).parse_all(wasm) {
        match payload.unwrap() {
            Payload::TypeSection(r) => {
                for group in r {
                    let group = group.unwrap();
                    let n = group.types().len();
                    alone.extend(std::iter::repeat_n(n == 1, n));
                    types.extend(group.into_types());
                }
            }
            Payload::ImportSection(r) => {
                for i in r.into_imports() {
                    let i = i.unwrap();
                    if let TypeRef::Func(t) | TypeRef::FuncExact(t) = i.ty {
                        raw.push((i.module.to_string(), i.name.to_string(), t));
                    }
                }
            }
            _ => {}
        }
    }
    let t = Types {
        types: &types,
        alone: &alone,
    };
    raw.into_iter().map(|(m, n, i)| (m, n, t.func(i))).collect()
}

/// A function type's spelling, parsed.
fn fn_type(f: &str) -> FnType {
    match ts_gen_abi::text::parse_type(f) {
        Ok(Type::Fn(f)) => *f,
        other => panic!("`{f}` is no function type: {other:?}"),
    }
}

/// A module's trampoline exports, `tw:call:F`, with their types.
fn exports(wasm: &[u8], keep: impl Fn(&str) -> bool) -> Vec<(String, FuncType)> {
    let mut types: Vec<SubType> = Vec::new();
    let mut alone: Vec<bool> = Vec::new();
    let mut funcs: Vec<u32> = Vec::new();
    let mut out = Vec::new();
    for payload in Parser::new(0).parse_all(wasm) {
        match payload.unwrap() {
            Payload::TypeSection(r) => {
                for group in r {
                    let group = group.unwrap();
                    let n = group.types().len();
                    alone.extend(std::iter::repeat_n(n == 1, n));
                    types.extend(group.into_types());
                }
            }
            Payload::ImportSection(r) => {
                for i in r.into_imports() {
                    if let TypeRef::Func(t) | TypeRef::FuncExact(t) = i.unwrap().ty {
                        funcs.push(t);
                    }
                }
            }
            Payload::FunctionSection(r) => {
                for t in r {
                    funcs.push(t.unwrap());
                }
            }
            Payload::ExportSection(r) => {
                for e in r {
                    let e = e.unwrap();
                    if e.kind == wasmparser::ExternalKind::Func && keep(e.name) {
                        out.push((e.name.to_string(), e.index));
                    }
                }
            }
            _ => {}
        }
    }
    let t = Types {
        types: &types,
        alone: &alone,
    };
    out.into_iter()
        .map(|(n, i)| (n, t.func(funcs[i as usize])))
        .collect()
}

struct Types<'a> {
    types: &'a [SubType],
    alone: &'a [bool],
}

impl Types<'_> {
    fn func(&self, i: u32) -> FuncType {
        let CompositeInnerType::Func(f) = &self.types[i as usize].composite_type.inner else {
            panic!("type {i} is not a function type");
        };
        FuncType {
            params: f.params().iter().map(|v| self.val(*v)).collect(),
            results: f.results().iter().map(|v| self.val(*v)).collect(),
        }
    }

    fn val(&self, v: wasmparser::ValType) -> ValType {
        match v {
            wasmparser::ValType::I32 => ValType::I32,
            wasmparser::ValType::I64 => ValType::I64,
            wasmparser::ValType::F32 => ValType::F32,
            wasmparser::ValType::F64 => ValType::F64,
            wasmparser::ValType::V128 => panic!("v128 is not in the ABI"),
            wasmparser::ValType::Ref(r) => {
                let heap = match r.heap_type() {
                    HeapType::Abstract {
                        ty: AbstractHeapType::Extern,
                        shared: false,
                    } => Heap::Extern,
                    HeapType::Abstract {
                        ty: AbstractHeapType::Any,
                        shared: false,
                    } => Heap::Any,
                    HeapType::Concrete(i) => {
                        Heap::Def(Box::new(self.def(i.as_module_index().unwrap())))
                    }
                    h => panic!("the heap type {h:?} is not in the ABI"),
                };
                ValType::Ref(RefType {
                    nullable: r.is_nullable(),
                    heap,
                })
            }
        }
    }

    fn def(&self, i: u32) -> Def {
        let t = &self.types[i as usize];
        assert!(
            self.alone[i as usize] && t.is_final && t.supertype_idxs.is_empty(),
            "type {i} isn't a final singleton rec group"
        );
        let storage = |f: &wasmparser::FieldType| match f.element_type {
            StorageType::I8 => Storage::I8,
            StorageType::I16 => Storage::I16,
            StorageType::Val(v) => Storage::Val(self.val(v)),
        };
        match &t.composite_type.inner {
            CompositeInnerType::Array(a) if a.0.mutable => Def::Array(storage(&a.0)),
            CompositeInnerType::Struct(s) if s.fields.iter().all(|f| !f.mutable) => {
                Def::Struct(s.fields.iter().map(storage).collect())
            }
            _ => panic!("type {i} is not an ABI type"),
        }
    }
}

#[test]
fn imports_match() {
    let Some(zena) = zena() else {
        return;
    };
    let mut report = HashMap::new();
    for (name, path) in fixtures() {
        let ir = read_ir(&path);
        let main = path.with_extension("main.zena");
        let cov = check_imports(&zena, &name, &ir, None);
        report.insert(name.clone(), cov);
        if main.exists() {
            let cov = check_imports(&zena, &name, &ir, Some(&main));
            assert!(cov.generic > 0, "{name}.main.zena instantiates nothing");
            report.insert(format!("{name}.main"), cov);
        }
    }
    let mut names: Vec<_> = report.keys().cloned().collect();
    names.sort();
    for n in names {
        let c = &report[&n];
        eprintln!(
            "{n}: {} imports, {} generic instantiations, {} skipped",
            c.imports, c.generic, c.skipped
        );
    }
}

/// Compiles each IR with a `tests/fixtures/<name>.app.zena` app through
/// its entry module, and checks the exports' types are the IR's.
#[test]
fn exports_match() {
    let Some(zena) = zena() else {
        return;
    };
    let app = |name: &str| {
        Some(crate_root().join(format!("tests/fixtures/{name}.app.zena"))).filter(|a| a.exists())
    };
    for (name, path) in fixtures() {
        let ir = read_ir(&path);
        let Some(app) = app(&name) else {
            continue;
        };
        let dir = TempDir::new(&format!("{name}-app"));
        let libs = libs(&ir);
        write_libs(&libs, &dir.0);
        let out = generate(
            &ir,
            &libs,
            &zena_bindgen::Options {
                entry: Some(zena_bindgen::Entry {
                    bindings: format!("./{name}.zena"),
                    app: "./app.zena".into(),
                }),
                ..Default::default()
            },
        );
        std::fs::write(dir.0.join(format!("{name}.zena")), &out.zena).unwrap();
        std::fs::copy(&app, dir.0.join("app.zena")).unwrap();
        let entry = dir.0.join("main.zena");
        std::fs::write(&entry, out.entry.unwrap()).unwrap();
        let wasm = compile(&zena, &entry, &dir.0.join(format!("{name}.wasm")));

        let profile = zena_bindgen::profile();
        let lib_irs: Vec<&Ir> = libs.iter().collect();
        let layouts = Layouts::with_libs(&ir, &lib_irs, &profile);
        let skipped: BTreeSet<&str> = out.skipped.iter().map(|s| s.key.as_str()).collect();
        let mut want: BTreeMap<String, FuncType> = BTreeMap::new();
        for k in layouts.keys.members() {
            if k.role == Role::Export && !skipped.contains(k.key.as_str()) {
                want.insert(k.key.clone(), layouts.member(&k, &[]).unwrap().core());
            }
        }
        assert!(!want.is_empty(), "{name} has no exports");
        let got: BTreeMap<String, FuncType> = exports(&wasm, |e| want.contains_key(e))
            .into_iter()
            .collect();
        assert_eq!(got, want, "{name}: the exports aren't the IR's");
    }
}

/// A callback type whose trampoline can't be built skips every member
/// that takes it, not only the first.
#[test]
fn skipped_trampoline_skips_each_member() {
    let ir: Ir = ts_gen_abi::text::parse(
        "ir 1;\nclass Probe {\n  first(f: fn(arr<f16>));\n  second(f: fn(arr<f16>));\n}\n",
    )
    .unwrap();
    let out = zena_bindgen::generate(&ir, &zena_bindgen::Options::default()).unwrap();
    let skipped: Vec<&str> = out.skipped.iter().map(|s| s.key.as_str()).collect();
    assert_eq!(
        skipped,
        ["Probe#first(fn(arr<f16>))", "Probe#second(fn(arr<f16>))"]
    );
}

/// Builds `tests/fixtures/<name>.tw` with its app, through the entry
/// module and the bridge, and runs `<name>.run.mjs` over them in node with
/// `args`: what it prints.
fn run_fixture(zena: &(PathBuf, PathBuf), name: &str, args: &[&str]) -> String {
    let ir = read_ir(&crate_root().join(format!("tests/fixtures/{name}.tw")));
    run_ir(zena, name, &ir, args)
}

fn run_ir(zena: &(PathBuf, PathBuf), name: &str, ir: &Ir, args: &[&str]) -> String {
    let fixtures = crate_root().join("tests/fixtures");
    let dir = TempDir::new(&format!("{name}-run-{}", args.join("-")));
    let out = generate(
        ir,
        &[],
        &zena_bindgen::Options {
            entry: Some(zena_bindgen::Entry {
                bindings: format!("./{name}.zena"),
                app: "./app.zena".into(),
            }),
            ..Default::default()
        },
    );
    std::fs::write(dir.0.join(format!("{name}.zena")), &out.zena).unwrap();
    std::fs::copy(
        fixtures.join(format!("{name}.app.zena")),
        dir.0.join("app.zena"),
    )
    .unwrap();
    let entry = dir.0.join("main.zena");
    std::fs::write(&entry, out.entry.unwrap()).unwrap();
    let language = compile(zena, &entry, &dir.0.join("language.wasm"));
    let bridge = ts_gen_bridge::generate(ir, &zena_bindgen::profile(), &language)
        .unwrap_or_else(|e| panic!("{name}: {e}"));
    std::fs::write(dir.0.join("bridge.js"), bridge.js).unwrap();
    std::fs::write(dir.0.join("bridge.wasm"), bridge.wasm).unwrap();
    let script = dir.0.join("run.mjs");
    std::fs::copy(fixtures.join(format!("{name}.run.mjs")), &script).unwrap();
    let o = Command::new("node")
        .arg(&script)
        .args(args)
        .output()
        .expect("node runs");
    assert!(
        o.status.success(),
        "{name}.run.mjs:\n{}{}",
        String::from_utf8_lossy(&o.stdout),
        String::from_utf8_lossy(&o.stderr)
    );
    String::from_utf8_lossy(&o.stdout).into_owned()
}

/// A JS exception reaches the export's caller: one no `throws` declares
/// unwinds through Zena as itself, and a declared one fails the Zena
/// future, which rejects as its arm.
#[test]
fn errors_reach_the_caller() {
    let Some(zena) = zena() else {
        return;
    };
    assert_eq!(
        run_fixture(&zena, "unwind", &["sync", "before", "typedAfter"]),
        "sync: SyntaxError: boom!\nbefore: SyntaxError: boom!\ntypedAfter: TypeError: typed!\n"
    );
}

/// A constant is a `let` or a static field of its own type, holding its
/// value exactly: the least and greatest of each integer type, and floats
/// written out in full, read by the app and passed to JS.
#[test]
fn constants_hold_their_values() {
    let Some(zena) = zena() else {
        return;
    };
    let expected = "\
ELEMENT_NODE number 1
TIMEOUT_IGNORED number -1
content-length number 2147483647
make number 1
sized number 2
I8_MIN number -128
I8_MAX number 127
U8_MAX number 255
I16_MIN number -32768
I16_MAX number 32767
U16_MAX number 65535
I32_MIN number -2147483648
I32_MAX number 2147483647
U32_MAX number 4294967295
I53_MIN bigint -9007199254740991
I53_MAX bigint 9007199254740991
U53_MAX bigint 9007199254740991
I64_MIN bigint -9223372036854775808
I64_MAX bigint 9223372036854775807
U64_ZERO bigint 0
U64_MAX bigint 9223372036854775807
F16_HALF number 0.5
F16_MAX number 65504
F16_MIN number -65504
F16_LEAST number 5.960464477539063e-8
F32_FRACTION number -0.15625
F32_MAX number 3.4028234663852886e+38
F32_LEAST number 1.401298464324817e-45
F64_INT number 9007199254740992
F64_FRACTION number 0.1
F64_LARGE number 1e+21
F64_MAX number 1.7976931348623157e+308
F64_LEAST number 5e-324
count number 1
FILTER_ACCEPT number 1
MAP_READ number 1
HALF number 0.5
VERSION number 3
version number 4
LEVEL number 0.5
";
    assert_eq!(run_fixture(&zena, "constants", &[]), expected);
}

/// An enum of literals of more than one kind crosses as its arm's index:
/// JS is given the arm's literal, a string, a boolean or a number, and
/// each literal is read as its arm.
#[test]
fn literals_of_each_kind_cross() {
    let Some(zena) = zena() else {
        return;
    };
    assert_eq!(
        run_fixture(&zena, "literals", &["written", "read"]),
        "written: string:auto boolean:true number:0 number:-1\n\
         read: Auto True Zero NegOne\n"
    );
}

/// A `{@slice mut view}` parameter is the caller's array for the call: with no
/// memory to view, what the callee writes into it is in the Zena array
/// when the call returns.
#[test]
fn hinted_view_is_written_into() {
    let Some(zena) = zena() else {
        return;
    };
    let fixture = repo_root().join("tests/lower/sequences.d.ts");
    let (module, gctx) = ts_gen::parse(&[fixture], Some("sequences")).unwrap();
    let mut ir = ts_gen::lower::lower(&module, &gctx).ir;
    ir.items.extend(
        ts_gen_abi::text::parse("ir 1;\n\nexport filled(): u32;\n")
            .unwrap()
            .items,
    );
    assert_eq!(run_ir(&zena, "view-hint", &ir, &["filled"]), "filled: 28\n");
}

/// A future fulfilled with a value that isn't its type fails its awaiter
/// with the future's error, as a rejection does.
#[test]
fn mistyped_value_fails_the_await() {
    let Some(zena) = zena() else {
        return;
    };
    assert_eq!(
        run_fixture(&zena, "unwind", &["mistypedValue", "mistypedValueAs"]),
        "mistypedValue: err's TypeError\nmistypedValueAs: TypeErr's TypeError\n"
    );
}

/// A `future<T?>` awaits to its none or its value, and fails as any other
/// on a value that isn't a `T`.
#[test]
fn optional_value_awaits() {
    let Some(zena) = zena() else {
        return;
    };
    assert_eq!(
        run_fixture(
            &zena,
            "unwind",
            &["optionalValue", "optionalValueAs", "optionalValueOf"]
        ),
        "optionalValue: none, two, err's TypeError\n\
         optionalValueAs: none, two, TypeErr's TypeError\n\
         optionalValueOf: none, two, text, err's TypeError\n"
    );
}

/// A `future<T!>` awaits to its none on `null` alone: `undefined` isn't a
/// `T`, and fails it.
#[test]
fn null_value_awaits() {
    let Some(zena) = zena() else {
        return;
    };
    assert_eq!(
        run_fixture(
            &zena,
            "unwind",
            &["nullValue", "nullValueAs", "nullValueOf"]
        ),
        "nullValue: none, two, err's TypeError\n\
         nullValueAs: none, two, TypeErr's TypeError\n\
         nullValueOf: none, two, err's TypeError\n"
    );
}

/// A reference's `future<T!>` awaits as a scalar's does, and a
/// `future<Any!>`'s `undefined` is a value. The reference is workers-types'
/// `KVNamespace#get(key, "arrayBuffer")`, a `Promise<ArrayBuffer | null>`.
#[test]
fn null_reference_awaits() {
    let Some(zena) = zena() else {
        return;
    };
    assert_eq!(
        run_fixture(
            &zena,
            "unwind",
            &["nullReference", "nullReferenceAs", "nullAny"]
        ),
        "nullReference: none, a buffer, err's TypeError\n\
         nullReferenceAs: none, a buffer, TypeErr's TypeError\n\
         nullAny: a value, null, text\n"
    );
}

/// A Zena future's none resolves a `future<T!>` with `null`: one an export
/// returns, one JS is passed, and one a callback returns.
#[test]
fn null_value_resolves() {
    let Some(zena) = zena() else {
        return;
    };
    assert_eq!(
        run_fixture(
            &zena,
            "unwind",
            &["noReference", "noNumber", "noAny", "nullSettles"]
        ),
        "noReference: null\n\
         noNumber: null\n\
         noAny: null\n\
         nullSettles: null, null, null, null, null\n"
    );
}

/// The type arguments `__tw_await` and `__tw_promise` are instantiated at
/// in `zena`, which name `get<T>` and `resolve<T>`.
fn future_instantiations(zena: &str) -> Vec<&str> {
    let mut out = Vec::new();
    for f in ["__tw_await<", "__tw_promise<"] {
        for (at, _) in zena.match_indices(f) {
            let args = &zena[at + f.len()..];
            let mut depth = 1;
            let end = args
                .find(|c| {
                    match c {
                        '<' => depth += 1,
                        '>' => depth -= 1,
                        _ => {}
                    }
                    depth == 0
                })
                .unwrap();
            if args[end..].starts_with(">(") {
                out.push(&args[..end]);
            }
        }
    }
    out
}

/// Zena spells `T | null` and `Option<T>` as `T?`, so no operation of a
/// `future<T!>` is named by either, in any position: only the `future<T?>`
/// is. As a type argument a `future<T!>` is the box of the class that
/// spells the `T!`.
#[test]
fn null_future_is_not_spelled_optional() {
    let ir: Ir = ts_gen_abi::text::parse(
        "ir 1;\n\
         class ArrayBuffer {}\n\
         class Holder<T> {\n  get(): T;\n}\n\
         interface KVNamespace {\n  getArrayBuffer(key: str): future<ArrayBuffer!>;\n  \
         getText(key: str): future<str!>;\n  getJson<T>(key: str): future<Holder<T>!>;\n}\n\
         orUndefined(): future<ArrayBuffer?>;\n\
         anyOrNull(): future<Any!>;\n\
         maybe(): future<ArrayBuffer!>?;\n\
         settled(f: future<ArrayBuffer!>, g: future<f64!>);\n\
         settledOf<T>(f: future<T!>);\n\
         called(f: fn(future<ArrayBuffer!>) -> future<ArrayBuffer!>);\n\
         calledOf<T>(f: fn() -> future<T!>);\n\
         calling(): fn() -> future<ArrayBuffer!>;\n\
         held(): Holder<future<ArrayBuffer!>>;\n\
         export resolved(): future<ArrayBuffer!>;\n\
         export resolvedNumber(): future<f64!>;\n\
         export resolvedAny(f: future<Any!>): future<Any!>;\n",
    )
    .unwrap();
    let opts = zena_bindgen::Options {
        entry: Some(zena_bindgen::Entry {
            bindings: "./bindings.zena".into(),
            app: "./app.zena".into(),
        }),
        ..Default::default()
    };
    let out = generate(&ir, &[], &opts);
    let entry = out.entry.unwrap();
    let at: Vec<&str> = [out.zena.as_str(), entry.as_str()]
        .into_iter()
        .flat_map(future_instantiations)
        .filter(|t| t.ends_with(" | null") || t.starts_with("Option<"))
        .collect();
    assert_eq!(at, ["ArrayBuffer | null"], "a `T!` is spelled `T?`");
    assert_eq!(out.skipped, [], "a `future<T!>` skips members");
    let held = "export function held(): Holder<FutureBox<ArrayBufferNull>> {";
    assert!(out.zena.contains(held), "no `{held}`");
}

/// Zena spells `T | null` as `T?`, so a `T!` type argument is a class
/// spelled `T!`: its members and its future's operations aren't named as a
/// `T?`'s are. The map is workers-types' `KVNamespace#get(keys, "text")`,
/// a `Promise<Map<string, string | null>>`. A type parameter's default is
/// a type argument too. Where no class spells it, a scalar's or a type
/// parameter's, the member is skipped.
#[test]
fn null_type_argument_is_not_spelled_optional() {
    let ir: Ir = ts_gen_abi::text::parse(
        "ir 1;\n\
         class A {}\n\
         class Holder<T> { get(): T; }\n\
         class Slot<T = A!> { get(): T; }\n\
         heldA(): Holder<A!>;\n\
         heldOpt(): Holder<A?>;\n\
         heldNumber(): Holder<F64!>;\n\
         class Map<K, V> {\n  get(key: K): V?;\n}\n\
         interface KVNamespace {\n  \
         getText(key: arr<str>): future<Map<Str, Str!>>;\n  \
         getJson<ExpectedValue = Any>(key: arr<str>): future<Map<Str, ExpectedValue!>>;\n}\n",
    )
    .unwrap();
    let out = generate(&ir, &[], &zena_bindgen::Options::default());
    for line in [
        "@spelling(\"A!\")\nexport extension class ANull on (A | null) {",
        "export function heldA(): Holder<ANull> {",
        "export function heldOpt(): Holder<A | null> {",
        "export extension class Slot<T = ANull> on externref {",
        "@spelling(\"str!\")\nexport extension class StrNull on (externref | null) {",
        "  getText(key: FixedArray<String>): Future<Map<String, StrNull>> {",
        "    return __tw_await<Map<String, StrNull>>(r0 as externref);",
    ] {
        assert!(out.zena.contains(line), "no `{line}`");
    }
    let skipped: Vec<(&str, &str)> = out
        .skipped
        .iter()
        .map(|s| (s.key.as_str(), s.reason.as_str()))
        .collect();
    assert_eq!(
        skipped,
        [
            (
                "KVNamespace#getJson(arr<str>)",
                "a `T!` over a type parameter as a type argument, which Zena spells `T?`"
            ),
            (
                "heldNumber()",
                "a scalar's `T!` as a type argument, which no Zena type lays out"
            ),
        ]
    );
}

/// Zena lays an `Option` of a `String | null` out as a struct, so a `Str?`
/// type argument is a class spelled `str?`, whose `Option` is the IR's
/// `str?`. The record is lib.dom's `URLPatternComponentResult#groups`, a
/// `Record<string, string | undefined>`, whose `at` reads a `V?`.
#[test]
fn optional_string_argument_is_a_class() {
    let ir: Ir = ts_gen_abi::text::parse(
        "ir 1;\n\
         interface Record<V> {\n  @js(index)\n  at(key: str): V?;\n  \
         @js(index)\n  setAt(key: str, value: V);\n}\n\
         interface URLPatternComponentResult {\n  get groups(): Record<Str?>;\n}\n\
         unboxed(): Record<str?>;\n",
    )
    .unwrap();
    let out = generate(&ir, &[], &zena_bindgen::Options::default());
    assert_eq!(out.skipped, [], "a `Str?` type argument skips members");
    for line in [
        "@spelling(\"str?\")\nexport extension class StrOpt on (externref | null) {",
        "  groups: Record<StrOpt> {",
        "export function unboxed(): Record<StrOpt> {",
    ] {
        assert!(out.zena.contains(line), "no `{line}`");
    }
}

/// What Zena doesn't take of a subclass's methods under an inherited name
/// is left out, each a member of lib.dom: an overload that overlaps the
/// signature it inherits (`HTMLCollectionOf<T>`'s `setAt`, and
/// `CustomStateSet`'s `forEach` over std's `Set`), one that overlaps an
/// overload of a class beside it (`CookieStore`'s keyed listener), and an
/// override after the class's first, with a result of its own
/// (`DOMPoint.fromPoint`).
/// The rest of each class stays, and `imports_match` compiles it.
#[test]
fn subclass_overloads_zena_refuses_are_skipped() {
    let ir = read_ir(&crate_root().join("tests/fixtures/subclass-overloads.tw"));
    let out = generate(&ir, &libs(&ir), &zena_bindgen::Options::default());
    let skipped: Vec<(&str, &str)> = out
        .skipped
        .iter()
        .map(|s| (s.key.as_str(), s.reason.as_str()))
        .collect();
    assert_eq!(
        skipped,
        [
            (
                "CookieStore#addEventListener(K,fn(CookieStoreEventMap[K])->Any)",
                "a Zena bug: an overload is held to `AbortSignal`'s `addEventListener`, which the class doesn't inherit"
            ),
            (
                "DOMPoint.fromPoint(DOMPointInit)",
                "a Zena bug: an override after the class's first `fromPoint` is typed as `DOMPointReadOnly`'s"
            ),
            (
                "HTMLCollectionOf#setAt(u32,T)",
                "an overload that overlaps the `setAt` it inherits from `HTMLCollectionBase`, which Zena takes none of in a subclass"
            ),
            (
                "CustomStateSet#forEach(fn(str,str,CustomStateSet))",
                "an overload that overlaps the `forEach` it inherits from `Set`, which Zena takes none of in a subclass"
            ),
            (
                "CustomStateSet#forEach(fn(str,str,CustomStateSet),Any)",
                "an overload that overlaps the `forEach` it inherits from `Set`, which Zena takes none of in a subclass"
            ),
        ]
    );
    for line in [
        "  addEventListener(type_: String, listener: (a0: Event) => externref | null): void {",
        "  static fromPoint(): DOMPoint {",
        "  at(i: u32): Option<T> {",
    ] {
        assert!(out.zena.contains(line), "no `{line}`");
    }
    for line in [
        "(a0: CookieChangeEvent) =>",
        "  static fromPoint(other: DOMPointInit): DOMPoint {",
        "  setAt(i: u32, value: T): void {",
        "a2: CustomStateSet) =>",
    ] {
        assert!(!out.zena.contains(line), "`{line}` is written");
    }
}

/// The imports of `tests/fixtures/<name>.main.zena` compiled against the
/// fixture's bindings, by module and name.
fn main_imports(zena: &(PathBuf, PathBuf), name: &str) -> BTreeSet<(String, String)> {
    let fixtures = crate_root().join("tests/fixtures");
    let ir = read_ir(&fixtures.join(format!("{name}.tw")));
    let dir = TempDir::new(&format!("{name}-names"));
    let out = generate(&ir, &[], &zena_bindgen::Options::default());
    std::fs::write(dir.0.join(format!("{name}.zena")), &out.zena).unwrap();
    let entry = dir.0.join(format!("{name}.main.zena"));
    std::fs::copy(fixtures.join(format!("{name}.main.zena")), &entry).unwrap();
    let wasm = compile(zena, &entry, &dir.0.join(format!("{name}.wasm")));
    imports(&wasm)
        .into_iter()
        .map(|(module, field, _)| (module, field))
        .collect()
}

/// A member and a future operation over a `T!` type argument are imported
/// at the `T!`, and those over a `T?` at the `T?`: a `Str?`'s too, which
/// is a class as a `Str!` is.
#[test]
fn null_type_argument_names_its_imports() {
    let Some(zena) = zena() else {
        return;
    };
    let imports = main_imports(&zena, "null-args");
    let named: Vec<&str> = imports
        .iter()
        .map(|(_, field)| field.as_str())
        .filter(|field| {
            ["Holder#get<", "Map#get<", "Record#at<", "get<"]
                .iter()
                .any(|p| field.starts_with(p))
        })
        .collect();
    assert_eq!(
        named,
        [
            "get<A!>",
            "get<Map<str,str!>>",
            "Holder#get<A!>()",
            "Holder#get<A?>()",
            "Holder#get<Any!>()",
            "Holder#get<Holder<A!>!>()",
            "Holder#get<future<A!>>()",
            "Map#get<str,str!>(K)",
            "Record#at<str?>(str)",
        ]
    );
}

/// A `T!` type argument reads `null` alone as its none and writes its none
/// as `null`, where a `T?` reads `undefined` too and writes `undefined`.
#[test]
fn null_type_argument_crosses_as_null() {
    let Some(zena) = zena() else {
        return;
    };
    assert_eq!(
        run_fixture(
            &zena,
            "null-args",
            &["nullArgument", "optionalArgument", "nullWritten"]
        ),
        "nullArgument: none, an A, err's TypeError\n\
         optionalArgument: none, none, an A\n\
         nullWritten: null, undefined\n"
    );
}

/// The values of workers-types' `Promise<Map<string, string | null>>` are
/// `str!`: a stored `null` is a callback's none, `get` reads it as it does
/// a missing key (its `V?` is a `str?`), a none is stored as `null`, and a
/// stored `undefined` isn't a value.
#[test]
fn null_map_values_cross_as_null() {
    let Some(zena) = zena() else {
        return;
    };
    assert_eq!(
        run_fixture(&zena, "null-args", &["nullValues", "undefinedValue"]),
        "nullValues: held=held absent=none held, no value; text, null\n\
         undefinedValue: err's TypeError\n"
    );
}

/// The values of lib.dom's `Record<string, string | undefined>` are `str?`:
/// `at` reads a stored `undefined` as it does a missing key (its `V?` is a
/// `str?`), and a none is stored as `undefined`.
#[test]
fn optional_record_values_cross() {
    let Some(zena) = zena() else {
        return;
    };
    assert_eq!(
        run_fixture(&zena, "null-args", &["optionalValues"]),
        "optionalValues: name, no value, no value; text, undefined\n"
    );
}

/// A `future<Any>` awaits to `null` or its value, `undefined` among them,
/// and a Zena one resolves with `null`.
#[test]
fn any_value_awaits() {
    let Some(zena) = zena() else {
        return;
    };
    assert_eq!(
        run_fixture(&zena, "unwind", &["anyValue", "anyNull"]),
        "anyValue: a value, null, text\nanyNull: null\n"
    );
}

/// A `future<A | B>` awaits to the arm its value is, and a value that is
/// neither fails it.
#[test]
fn union_value_awaits() {
    let Some(zena) = zena() else {
        return;
    };
    assert_eq!(
        run_fixture(&zena, "unwind", &["unionValue"]),
        "unionValue: the number two, the string text, err's TypeError\n"
    );
}

/// A `T?!` reads and writes its three states: `undefined`, `null` and a
/// value.
#[test]
fn nested_empties_cross() {
    let Some(zena) = zena() else {
        return;
    };
    assert_eq!(
        run_fixture(&zena, "unwind", &["threeStates"]),
        "threeStates: undefined, null, text; undefined, null, text\n"
    );
}

/// An exception no `throws` declares, thrown after an await, settles the
/// export's promise.
#[test]
#[ignore = "Zena can't catch a JS exception: it unwinds the tick, and the future stays pending"]
fn undeclared_error_after_await() {
    let Some(zena) = zena() else {
        return;
    };
    assert_ne!(run_fixture(&zena, "unwind", &["after"]), "after: pending\n");
}

/// `std`, the lib other IRs resolve against, binds whole but for the
/// comparators whose `number | bigint` result Zena has no type for, and
/// compiles, with its imports' types the IR's.
#[test]
fn std_lib() {
    let ir = read_ir(&repo_root().join("abi/std.tw"));
    let out = zena_bindgen::generate(&ir, &zena_bindgen::Options::default()).unwrap();
    let skipped: Vec<&str> = out.skipped.iter().map(|s| s.key.as_str()).collect();
    assert_eq!(
        skipped,
        [
            "BigInt64Array#sort(fn(i64,i64)->BigInt64ArrayCompareFn)",
            "BigUint64Array#sort(fn(u64,u64)->BigUint64ArrayCompareFn)",
        ],
        "std skips members"
    );
    let Some(zena) = zena() else {
        return;
    };
    let cov = check_imports(&zena, "std", &ir, None);
    assert!(cov.imports > 1000, "{cov:?}");
}

#[test]
fn workers_types() {
    let Some(zena) = zena() else {
        return;
    };
    let fixture = repo_root().join("workers/workers-types-5.20261030.1/index.d.ts");
    let (module, gctx) = ts_gen::parse(&[fixture], None).unwrap();
    let lowered = ts_gen::lower::lower(&module, &gctx);
    let text = ts_gen_abi::text::print(&lowered.ir);
    let ir = ts_gen_abi::text::parse(&text).unwrap();
    let cov = check_imports(&zena, "workers-types", &ir, None);
    eprintln!(
        "workers-types: {} imports, {} skipped",
        cov.imports, cov.skipped
    );
    assert!(cov.imports > 1000, "{cov:?}");
}

/// One `run.sh` at a time: each rebuilds the example's `out/`.
static WORKER: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// What `examples/zena-bindgen/example/run.sh <mode>` prints after its build: the
/// IR, the bindings and entry module, the Zena module and its bridge, then
/// the tour.
fn zena_worker_tour(mode: &str, zena: &(PathBuf, PathBuf), workerd: Option<&Path>) -> String {
    let _one = WORKER.lock().unwrap_or_else(|e| e.into_inner());
    let run = repo_root().join("examples/zena-bindgen/example/run.sh");
    let mut cmd = Command::new(&run);
    cmd.arg(mode)
        .env("ZENA", &zena.0)
        .env("ZENA_REPO_ROOT", &zena.1);
    if let Some(workerd) = workerd {
        cmd.env("WORKERD", workerd);
    }
    let out = cmd.output().expect("run.sh runs");
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(
        out.status.success(),
        "run.sh {mode}:\n{stdout}{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let (_, tour) = stdout.split_once("\n").expect("the `built` line");
    tour.to_string()
}

/// `examples/zena-bindgen/example` in node: the routes node can serve.
#[test]
fn zena_worker() {
    let Some(zena) = zena() else {
        return;
    };
    let tour = zena_worker_tour("node", &zena, None);
    assert_snapshot(
        &repo_root().join("examples/zena-bindgen/example/tour.node.txt"),
        &tour,
    );
}

/// workerd, or `None` to skip: `WORKERD` names it, else the one on `PATH`.
fn workerd() -> Option<PathBuf> {
    if let Some(path) = std::env::var_os("WORKERD") {
        return Some(PathBuf::from(path));
    }
    let on_path = Command::new("workerd")
        .arg("--version")
        .output()
        .is_ok_and(|o| o.status.success());
    if on_path {
        return Some(PathBuf::from("workerd"));
    }
    assert!(
        std::env::var_os("CI").is_none(),
        "WORKERD must name a workerd, or one be on PATH, under CI"
    );
    eprintln!("no workerd, skipping the workerd tour");
    None
}

/// `examples/zena-bindgen/example` served by workerd: every route of the tour.
#[test]
fn zena_worker_workerd() {
    let Some(zena) = zena() else {
        return;
    };
    let Some(workerd) = workerd() else {
        return;
    };
    let tour = zena_worker_tour("serve", &zena, Some(&workerd));
    assert_snapshot(
        &repo_root().join("examples/zena-bindgen/example/tour.workerd.txt"),
        &tour,
    );
}
