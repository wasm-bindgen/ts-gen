//! The Kotlin generator (`examples/kotlin-bindgen`), end to end.
//!
//! Every fixture IR is lowered under Kotlin's profile (`all-host`, with
//! `results = single` and `throws = js`), generated, and
//! compared against `examples/kotlin-bindgen/tests/snapshots/<fixture>/`. Then each
//! compiles as its own Kotlin/Wasm program (one Gradle build, a project per
//! fixture), and each module's interop surface is checked against the
//! lowered layouts: every
//! import is `(module, key)` or a `js_code` import its `links.tsv` renames
//! to one, every export is named by its key, and each has its core wire
//! type. workers-types and std are compiled and checked, but only their
//! skipped lists are snapshotted.
//!
//! Needs a JDK (Gradle provisions the rest), node (26+ in CI) for the
//! worker and runtime tests, and workerd for the worker's full tour; without
//! them a test is skipped locally and fails under `CI`. Any other failure fails everywhere. `TSGEN_SKIP_KOTLIN`
//! skips them outright, for CI jobs without a JDK. To update snapshots:
//!
//! ```sh
//! BLESS=1 cargo test --test kotlin
//! ```

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Mutex, OnceLock};

use ts_gen_abi::ir::{Decl, Ir, Meta};
use ts_gen_abi::json::{self, Json};
use ts_gen_abi::profile::Profile;

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).to_path_buf()
}

fn kotlin_dir() -> PathBuf {
    root().join("examples/kotlin-bindgen")
}

fn work() -> PathBuf {
    root().join("target/kotlin-test")
}

fn ci() -> bool {
    std::env::var_os("CI").is_some()
}

/// Whether to skip: `TSGEN_SKIP_KOTLIN` is set, or a tool is missing (a
/// JDK, and node when `node`), which fails under `CI` instead.
fn skipped(node: bool) -> bool {
    if std::env::var_os("TSGEN_SKIP_KOTLIN").is_some() {
        eprintln!("TSGEN_SKIP_KOTLIN is set, skipping");
        return true;
    }
    let java = std::env::var_os("JAVA_HOME")
        .map_or_else(|| "java".into(), |h| PathBuf::from(h).join("bin/java"));
    let missing = if Command::new(java).arg("-version").output().is_err() {
        "a JDK"
    } else if node && Command::new("node").arg("--version").output().is_err() {
        "node"
    } else {
        return false;
    };
    assert!(!ci(), "{missing} is required under CI");
    eprintln!("skipping: {missing} not found");
    true
}

/// `./gradlew` in `dir`.
fn gradle(dir: &Path, args: &[&str]) {
    let out = Command::new(kotlin_dir().join("gradlew"))
        .current_dir(dir)
        .arg("--quiet")
        .args(args)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "gradlew {} in {}:\n{}{}",
        args.join(" "),
        dir.display(),
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
}

/// The installed generator, built once: the tests share its build
/// directory, so concurrent `installDist`s race.
fn generator() -> PathBuf {
    static BUILT: OnceLock<()> = OnceLock::new();
    BUILT.get_or_init(|| gradle(&kotlin_dir(), &["installDist"]));
    kotlin_dir().join("build/install/kotlin-bindgen/bin/kotlin-bindgen")
}

struct Fixture {
    name: String,
    ir: Ir,
    snapshot: bool,
}

fn parse(path: &Path, libs: &[Ir]) -> Ir {
    let src = std::fs::read_to_string(path).unwrap();
    let ir = ts_gen_abi::text::parse(&src).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    let opts = ts_gen_abi::validate::Options {
        libs,
        ..Default::default()
    };
    ts_gen_abi::validate::validate_with(&ir, opts).unwrap();
    ir
}

/// The fixtures, libs first: `std` is generated as its own package, which
/// the fixtures that resolve against it depend on.
fn fixtures() -> Vec<Fixture> {
    let std = parse(&root().join("abi/std.tw"), &[]);
    let mut out = vec![
        Fixture {
            name: "std".into(),
            ir: std.clone(),
            snapshot: false,
        },
        Fixture {
            name: "sample".into(),
            ir: parse(&root().join("abi/tests/json/sample.tw"), &[]),
            snapshot: true,
        },
    ];
    let libs = [std];
    for name in ["unions", "deprecated", "implements"] {
        let path = format!("examples/zena-bindgen/tests/fixtures/{name}.tw");
        out.push(Fixture {
            name: name.into(),
            ir: parse(&root().join(path), &[]),
            snapshot: true,
        });
    }
    out.push(Fixture {
        name: "constants".into(),
        ir: parse(&kotlin_dir().join("tests/fixtures/constants.tw"), &[]),
        snapshot: true,
    });
    let mut paths: Vec<PathBuf> = std::fs::read_dir(root().join("tests/lower"))
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.extension().is_some_and(|e| e == "tw"))
        .collect();
    paths.sort();
    for p in paths {
        out.push(Fixture {
            name: p.file_stem().unwrap().to_string_lossy().into_owned(),
            ir: parse(&p, &libs),
            snapshot: true,
        });
    }
    let files = vec![root().join("tests/fixtures/workers-types.d.ts")];
    let (module, gctx) = ts_gen::parse(&files, None).unwrap();
    out.push(Fixture {
        name: "workers-types".into(),
        ir: ts_gen::lower::lower(&module, &gctx).ir,
        snapshot: false,
    });
    out
}

fn package(name: &str) -> String {
    format!("fixtures.{}", name.replace('-', "_"))
}

fn files(dir: &Path, base: &Path, out: &mut BTreeMap<String, String>) {
    for e in std::fs::read_dir(dir).unwrap() {
        let p = e.unwrap().path();
        if p.is_dir() {
            files(&p, base, out);
        } else {
            let rel = p
                .strip_prefix(base)
                .unwrap()
                .to_string_lossy()
                .replace('\\', "/");
            out.insert(rel, std::fs::read_to_string(&p).unwrap());
        }
    }
}

/// What the lowered JSON says the module imports and exports, with core
/// types: members, callback call imports and trampolines.
#[derive(Default)]
struct Surface {
    imports: BTreeMap<(String, String), String>,
    exports: BTreeMap<String, String>,
    /// Imports a module may have but needn't: `get<T>` of the futures it
    /// reads, and the runtime's.
    optional: BTreeMap<(String, String), String>,
}

fn import_key(o: &Json) -> (String, String) {
    let Json::Obj(o) = o else { unreachable!() };
    (s(get(o, "module")), s(get(o, "name")))
}

/// What `--runtime` adds: `tsgen.runtime`'s protocol imports and exports.
/// Also the `tw:ret` spill, which any module may use.
fn runtime(out: &mut Surface) {
    for vt in ts_gen_abi::protocol::SPILL_TYPES {
        out.optional
            .insert(("tw:ret".into(), vt.into()), format!("() -> ({vt})"));
        out.optional.insert(
            ("tw:ret".into(), format!("push:{vt}")),
            format!("({vt}) -> ()"),
        );
    }
    for (m, n, t) in [
        ("tw:future", "state", "(externref) -> (i32)"),
        ("tw:future", "cancel", "(externref) -> ()"),
        ("tw:future", "add_listener", "(externref, i32) -> ()"),
        ("tw:loop", "work_available", "(i32) -> ()"),
    ] {
        out.optional.insert((m.into(), n.into()), t.into());
    }
    for (n, t) in [
        ("tw:loop/tick", "(i32, i32) -> (i32)"),
        ("tw:loop/next_sleep", "(i32) -> (i64)"),
        ("tw:future/wake", "(i32) -> ()"),
    ] {
        out.exports.insert(n.into(), t.into());
    }
}

/// The profile Kotlin generates for: host carriers, with multi-value
/// results spilled and errors read and set without tags, since Kotlin
/// functions return one value and Kotlin can't declare Wasm tags.
fn kotlin_profile() -> Profile {
    let mut p = Profile::all_host();
    p.results = ts_gen_abi::profile::Results::Single;
    p.throws = ts_gen_abi::profile::Throws::Js;
    p
}

fn get<'a>(o: &'a [(String, Json)], k: &str) -> Option<&'a Json> {
    o.iter().find(|(n, _)| n == k).map(|(_, v)| v)
}

fn s(j: Option<&Json>) -> String {
    match j {
        Some(Json::Str(s)) => s.clone(),
        _ => String::new(),
    }
}

fn core(sig: &Json) -> String {
    let Json::Obj(o) = sig else {
        return String::new();
    };
    let Some(Json::Obj(c)) = get(o, "core") else {
        return String::new();
    };
    let list = |k| strs(get(c, k)).join(", ");
    format!("({}) -> ({})", list("params"), list("results"))
}

fn walk(j: &Json, out: &mut Surface) {
    match j {
        Json::Obj(o) => {
            if let (Some(key), Some(sig)) = (get(o, "key"), get(o, "sig")) {
                let key = s(Some(key));
                if s(get(o, "role")) == "import" {
                    out.imports.insert((s(get(o, "module")), key), core(sig));
                } else {
                    out.exports.insert(key, core(sig));
                }
            }
            // `tw:new` and the `tw:unbox` recovering its instance.
            if let (Some(key), Some(c @ Json::Obj(_)), Some(owner)) =
                (get(o, "key"), get(o, "construct"), get(o, "owner"))
            {
                out.optional
                    .insert(("tw:new".into(), s(Some(key))), core(c));
                out.optional.insert(
                    ("tw:unbox".into(), s(Some(owner))),
                    "(externref) -> (externref)".into(),
                );
            }
            // A box helper's `tw:box` and `tw:unbox`.
            for k in ["box", "unbox"] {
                if let Some(Json::Obj(b)) = get(o, k) {
                    let Some(i) = get(b, "import") else { continue };
                    let list = |k| strs(get(b, k)).join(", ");
                    out.optional.insert(
                        import_key(i),
                        format!("({}) -> ({})", list("params"), list("results")),
                    );
                }
            }
            if let (Some(t), Some(op)) = (get(o, "trampoline"), get(o, "op")) {
                out.exports.insert(s(Some(t)), core(op));
            }
            if let (Some(t), Some(Json::Obj(v))) = (get(o, "get"), get(o, "value")) {
                let wire = strs(get(v, "wire"));
                // The option's flag: the value's slots are spilled.
                out.optional
                    .insert(import_key(t), "(externref) -> (i32)".into());
                out.optional.insert(
                    import_key(get(o, "resolve").unwrap()),
                    format!(
                        "({}) -> ()",
                        [vec!["externref".into()], wire].concat().join(", ")
                    ),
                );
                out.optional.insert(
                    import_key(get(o, "new").unwrap()),
                    "() -> (externref)".into(),
                );
                let slots = enum_slots(get(o, "rejection"));
                out.optional.insert(
                    import_key(get(o, "errorOp").unwrap()),
                    "(externref) -> (i32)".into(),
                );
                // What a `get` throws is read as a `throws` of the rejection enum.
                if let Some(Json::Obj(e)) = get(o, "rejection") {
                    out.optional.insert(
                        ("tw:err".into(), s(get(e, "path"))),
                        "(externref) -> (i32)".into(),
                    );
                }
                out.optional.insert(
                    import_key(get(o, "reject").unwrap()),
                    format!("(externref, i32{slots}) -> ()"),
                );
            }
            if let (Some(r), Some(st)) = (get(o, "read"), get(o, "set")) {
                let slots = enum_slots(get(o, "enum"));
                out.optional
                    .insert(import_key(r), "(externref) -> (i32)".into());
                out.optional
                    .insert(import_key(st), format!("(i32{slots}) -> ()"));
            }
            if let (Some(Json::Obj(c)), Some(op)) = (get(o, "call"), get(o, "op")) {
                out.imports
                    .insert((s(get(c, "module")), s(get(c, "name"))), core(op));
            }
            for (_, v) in o {
                walk(v, out);
            }
        }
        Json::Arr(xs) => xs.iter().for_each(|x| walk(x, out)),
        _ => {}
    }
}

fn strs(j: Option<&Json>) -> Vec<String> {
    match j {
        Some(Json::Arr(xs)) => xs.iter().map(|x| s(Some(x))).collect(),
        _ => Vec::new(),
    }
}

/// `, s0, s1..`: an enum layout's slot types.
fn enum_slots(e: Option<&Json>) -> String {
    let Some(Json::Obj(e)) = e else {
        return String::new();
    };
    let Some(Json::Obj(shape)) = get(e, "shape") else {
        return String::new();
    };
    strs(get(shape, "slots"))
        .iter()
        .map(|t| format!(", {t}"))
        .collect()
}

fn val(v: &wasmparser::ValType) -> String {
    use wasmparser::ValType::*;
    match v {
        I32 => "i32".into(),
        I64 => "i64".into(),
        F32 => "f32".into(),
        F64 => "f64".into(),
        V128 => "v128".into(),
        Ref(r) if *r == wasmparser::RefType::EXTERNREF => "externref".into(),
        Ref(r) => format!("{r:?}"),
    }
}

/// A compiled module's imports `(module, name, type)` and exports
/// `name -> type`.
type Signatures = (Vec<(String, String, String)>, BTreeMap<String, String>);

fn compiled(wasm: &[u8]) -> Signatures {
    use wasmparser::{CompositeInnerType, ExternalKind, Parser, Payload, TypeRef};
    let mut types = Vec::new();
    let mut funcs = Vec::new();
    let mut imports = Vec::new();
    let mut exports = BTreeMap::new();
    let fmt = |f: &wasmparser::FuncType| {
        let l = |vs: &[wasmparser::ValType]| vs.iter().map(val).collect::<Vec<_>>().join(", ");
        format!("({}) -> ({})", l(f.params()), l(f.results()))
    };
    for p in Parser::new(0).parse_all(wasm) {
        match p.unwrap() {
            Payload::TypeSection(r) => {
                for g in r {
                    for t in g.unwrap().into_types() {
                        types.push(match &t.composite_type.inner {
                            CompositeInnerType::Func(f) => Some(fmt(f)),
                            _ => None,
                        });
                    }
                }
            }
            Payload::ImportSection(r) => {
                for i in r.into_imports() {
                    let i = i.unwrap();
                    if let TypeRef::Func(t) = i.ty {
                        funcs.push(t);
                        let ty = types[t as usize].clone().unwrap();
                        imports.push((i.module.to_string(), i.name.to_string(), ty));
                    }
                }
            }
            Payload::FunctionSection(r) => {
                for f in r {
                    funcs.push(f.unwrap());
                }
            }
            Payload::ExportSection(r) => {
                for e in r {
                    let e = e.unwrap();
                    if e.kind == ExternalKind::Func {
                        let t = funcs[e.index as usize];
                        exports.insert(e.name.to_string(), types[t as usize].clone().unwrap());
                    }
                }
            }
            _ => {}
        }
    }
    (imports, exports)
}

#[test]
fn kotlin() {
    if skipped(false) {
        return;
    }
    let generator = generator();
    // Kotlin reads `undefined` as null, so it can't hold the unit box.
    {
        let dir = work().join("box-none");
        std::fs::create_dir_all(&dir).unwrap();
        let ir = ts_gen_abi::text::parse("ir 1;\nf(v: Str?);").unwrap();
        let mut p = kotlin_profile();
        p.box_none = ts_gen_abi::profile::BoxNone::Unit;
        let lowered = dir.join("lowered.json");
        std::fs::write(&lowered, ts_gen_abi::json::lower(&ir, &p).pretty()).unwrap();
        let out = Command::new(&generator)
            .arg(&lowered)
            .arg(dir.join("out"))
            .output()
            .unwrap();
        assert!(!out.status.success());
        assert!(String::from_utf8_lossy(&out.stderr).contains("box-none = unit"));
    }
    let bless = std::env::var_os("BLESS").is_some();
    let check = work().join("check");
    let gen = check.join("gen");
    let _ = std::fs::remove_dir_all(&gen);
    std::fs::create_dir_all(&gen).unwrap();
    let mut projects = Vec::new();
    let profile = kotlin_profile();
    let mut failures = Vec::new();
    let mut surfaces: BTreeMap<String, (Surface, BTreeMap<String, String>)> = BTreeMap::new();
    let fixtures = fixtures();
    let lib_irs: Vec<&Ir> = fixtures
        .iter()
        .filter(|f| f.ir.lib.is_some())
        .map(|f| &f.ir)
        .collect();
    let mut deps = BTreeMap::new();
    for f in &fixtures {
        let libs: Vec<&Ir> =
            f.ir.with
                .iter()
                .map(|w| *lib_irs.iter().find(|l| l.lib.as_ref() == Some(w)).unwrap())
                .collect();
        let lib_names = f.ir.with.clone();
        deps.insert(f.name.clone(), lib_names.clone());
        let lowered = json::lower_with(&f.ir, &libs, &profile);
        let input = work().join(format!("{}.json", f.name));
        std::fs::write(&input, lowered.pretty()).unwrap();
        let project = gen.join(&f.name);
        let out = project.join("src");
        projects.push(f.name.clone());
        std::fs::create_dir_all(&project).unwrap();
        std::fs::write(
            project.join("build.gradle.kts"),
            format!(
                "@file:OptIn(org.jetbrains.kotlin.gradle.ExperimentalWasmDsl::class)\nplugins {{ kotlin(\"multiplatform\") }}\nkotlin {{\n    wasmJs {{ outputModuleName.set(\"{}\"); nodejs(); binaries.executable() }}\n    sourceSets.wasmJsMain {{\n        kotlin.srcDir(\"src\"); kotlin.srcDir(\"main\")\n        dependencies {{ {}}}\n    }}\n}}\n",
                module_name(&f.name),
                lib_names
                    .iter()
                    .map(|l| format!("implementation(project(\":{l}\")) "))
                    .collect::<String>()
            ),
        )
        .unwrap();
        let pkg = package(&f.name);
        std::fs::create_dir_all(project.join("main")).unwrap();
        std::fs::write(
            project.join("main/Main.kt"),
            format!("package {pkg}.main\n\nfun main() {{}}\n"),
        )
        .unwrap();
        let app = format!("{pkg}.app");
        let scaffold = out.join("app/App.kt");
        let status = Command::new(&generator)
            .args([input.to_str().unwrap(), out.to_str().unwrap()])
            .args(["--package", &pkg, "--app-package", &app])
            .args(
                lib_names
                    .iter()
                    .flat_map(|l| ["--lib".to_string(), format!("{l}={}", package(l))]),
            )
            .args(lib_names.is_empty().then_some("--runtime"))
            .args(["--scaffold", scaffold.to_str().unwrap()])
            .output()
            .unwrap();
        assert!(
            status.status.success(),
            "{}: {}",
            f.name,
            String::from_utf8_lossy(&status.stderr)
        );
        let mut actual = BTreeMap::new();
        files(&out, &out, &mut actual);
        let mut surface = Surface::default();
        walk(&lowered, &mut surface);
        if lib_names.is_empty() {
            runtime(&mut surface);
        }
        surfaces.insert(f.name.clone(), (surface, actual.clone()));
        let snap = kotlin_dir().join("tests/snapshots").join(&f.name);
        // The runtime is the generator's fixed source, not generated.
        actual.retain(|k, _| !k.starts_with("tsgen/runtime/"));
        if !f.snapshot {
            actual.retain(|k, _| k == "skipped.txt");
        }
        if bless {
            let _ = std::fs::remove_dir_all(&snap);
            for (rel, text) in &actual {
                let p = snap.join(rel);
                std::fs::create_dir_all(p.parent().unwrap()).unwrap();
                std::fs::write(p, text).unwrap();
            }
            continue;
        }
        let mut want = BTreeMap::new();
        if snap.exists() {
            files(&snap, &snap, &mut want);
        }
        if want != actual {
            let names: BTreeSet<&String> = want.keys().chain(actual.keys()).collect();
            for n in names {
                if want.get(n) != actual.get(n) {
                    let diff = similar::TextDiff::from_lines(
                        want.get(n).map_or("", String::as_str),
                        actual.get(n).map_or("", String::as_str),
                    );
                    failures.push(format!(
                        "{}/{n} differs:\n{}",
                        f.name,
                        diff.unified_diff().context_radius(2)
                    ));
                }
            }
        }
    }
    let includes: String = projects
        .iter()
        .map(|p| format!("include(\"{p}\")\nproject(\":{p}\").projectDir = file(\"gen/{p}\")\n"))
        .collect();
    std::fs::write(
        check.join("settings.gradle.kts"),
        format!("rootProject.name = \"check\"\n{includes}"),
    )
    .unwrap();
    std::fs::write(
        check.join("build.gradle.kts"),
        "plugins { kotlin(\"multiplatform\") version \"2.5.0-Beta2\" apply false }\nallprojects { repositories { mavenCentral() } }\n",
    )
    .unwrap();
    std::fs::write(check.join("gradle.properties"), "kotlin.daemon.jvmargs=-Xmx6g\norg.gradle.jvmargs=-Xmx2g\nkotlin.incremental.wasm=false\norg.gradle.caching=true\nkotlin.code.style=official\n").unwrap();
    gradle(
        &check,
        &["--continue", "compileDevelopmentExecutableKotlinWasmJs"],
    );
    for (name, (surface, out)) in &surfaces {
        let libs: Vec<_> = deps[name].iter().map(|l| &surfaces[l]).collect();
        let wasm = std::fs::read(gen.join(name).join(format!(
            "build/compileSync/wasmJs/main/developmentExecutable/kotlin/{}.wasm",
            module_name(name)
        )))
        .unwrap();
        check_surface(name, surface, out, &libs, &wasm, &mut failures);
    }
    assert!(failures.is_empty(), "{}", failures.join("\n\n"));
}

/// An external interface's supertypes are the class its class extends and
/// the interfaces it implements, so a value of the class is one of each.
/// The members it declares for them are extensions of the class, which a
/// call on it resolves to over the interface's.
#[test]
fn implemented_interfaces_are_supertypes() {
    if skipped(false) {
        return;
    }
    let dir = work().join("implements");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let ir = parse(
        &root().join("examples/zena-bindgen/tests/fixtures/implements.tw"),
        &[],
    );
    let lowered = dir.join("lowered.json");
    std::fs::write(&lowered, json::lower(&ir, &kotlin_profile()).pretty()).unwrap();
    let out = Command::new(generator())
        .arg(&lowered)
        .arg(dir.join("out"))
        .args(["--package", "implements"])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let bindings = std::fs::read_to_string(dir.join("out/implements/Bindings.kt")).unwrap();
    for line in [
        "external interface Window : EventTarget, AnimationFrameProvider, GlobalEventHandlers\n",
        "external interface Frame : Window, GlobalEventHandlers, Source<JsString>\n",
        "external interface Reader<T : JsAny?> : Source<T>\n",
        "fun AnimationFrameProvider.requestAnimationFrame(callback: (Double) -> Unit): Double {\n",
        "fun Window.requestAnimationFrame(callback: (Double) -> Unit): Double {\n",
        "var Window.onclick: String?\n",
    ] {
        assert!(
            bindings.contains(line),
            "no `{}` in:\n{bindings}",
            line.trim()
        );
    }
}

fn module_name(fixture: &str) -> String {
    fixture.replace('-', "_")
}

/// Checks one compiled module against its lowered layouts.
fn check_surface(
    name: &str,
    surface: &Surface,
    out: &BTreeMap<String, String>,
    libs: &[&(Surface, BTreeMap<String, String>)],
    wasm: &[u8],
    failures: &mut Vec<String>,
) {
    let (imports, exports) = compiled(wasm);
    let mut linked = BTreeMap::new();
    let mut want_imports = BTreeMap::new();
    let mut want_exports = BTreeMap::new();
    {
        let skipped: BTreeSet<&str> = out
            .get("skipped.txt")
            .map(|s| s.lines().filter_map(|l| l.split(": ").next()).collect())
            .unwrap_or_default();
        for l in out.get("links.tsv").map_or("", String::as_str).lines() {
            let f: Vec<&str> = l.split('\t').collect();
            linked.insert(f[1].to_string(), (f[2].to_string(), f[3].to_string()));
        }
        for (k, t) in &surface.imports {
            if !skipped.contains(k.1.as_str()) {
                want_imports.insert(k.clone(), (name.to_string(), t.clone()));
            }
        }
        for (k, t) in &surface.exports {
            if !skipped.contains(k.as_str()) {
                want_exports.insert(k.clone(), (name.to_string(), t.clone()));
            }
        }
    }
    // A lib's bindings are linked in, but only what the fixture uses is kept.
    let mut lib_imports = BTreeMap::new();
    for (ls, lout) in libs {
        for l in lout.get("links.tsv").map_or("", String::as_str).lines() {
            let f: Vec<&str> = l.split('\t').collect();
            linked.insert(f[1].to_string(), (f[2].to_string(), f[3].to_string()));
        }
        lib_imports.extend(ls.imports.iter().map(|(k, t)| (k.clone(), t.clone())));
        lib_imports.extend(ls.optional.iter().map(|(k, t)| (k.clone(), t.clone())));
    }
    lib_imports.extend(surface.optional.iter().map(|(k, t)| (k.clone(), t.clone())));
    let mut seen = BTreeSet::new();
    for (module, name, ty) in &imports {
        let key = match linked.get(name) {
            Some(k) if module == "js_code" => k.clone(),
            _ if module == "js_code"
                || !module.starts_with("tw:") && !want_imports.keys().any(|(m, _)| m == module) =>
            {
                continue
            }
            _ => (module.clone(), name.clone()),
        };
        match want_imports.get(&key) {
            None if lib_imports.get(&key) == Some(ty) => continue,
            Some((_, want)) if want == ty => {}
            Some((f, want)) => failures.push(format!(
                "{f}: import {key:?} is {ty}, the layout says {want}"
            )),
            None => failures.push(format!(
                "import {key:?} ({ty}) is no member's or operation's"
            )),
        }
        seen.insert(key);
    }
    for (key, (f, _)) in &want_imports {
        if !seen.contains(key) && !key.0.starts_with("tw:call") {
            failures.push(format!(
                "{f}: import {key:?} is missing from the compiled module"
            ));
        }
    }
    for (key, (f, want)) in &want_exports {
        match exports.get(key) {
            Some(ty) if ty == want => {}
            Some(ty) => failures.push(format!("{f}: export {key} is {ty}, the layout says {want}")),
            None if key.starts_with("tw:call:") => {}
            None => failures.push(format!(
                "{f}: export {key} is missing from the compiled module"
            )),
        }
    }
}

/// `examples/kotlin-bindgen/example` end to end in node, through the linked module
/// and its bridge: the routes of the tour node can serve.
#[test]
fn kotlin_worker() {
    if skipped(true) {
        return;
    }
    tour("node", "tour.node.txt");
}

/// `examples/kotlin-bindgen/example` served by workerd (`WORKERD`, else `workerd`
/// on the path): the whole tour, with its Durable Object, WebSockets, RPC
/// entrypoint and second service. Without workerd it is skipped locally
/// and fails under `CI`.
#[test]
fn kotlin_worker_workerd() {
    if skipped(true) {
        return;
    }
    let workerd = std::env::var_os("WORKERD").unwrap_or_else(|| "workerd".into());
    if Command::new(workerd).arg("--version").output().is_err() {
        assert!(!ci(), "workerd is required under CI");
        eprintln!("skipping: workerd not found");
        return;
    }
    tour("serve", "tour.txt");
}

/// What a mode of the worker's `run.sh` prints from its first route on,
/// against the copy the example keeps. The two modes share a build
/// directory, so one runs at a time.
fn tour(mode: &str, recorded: &str) {
    static BUILD: Mutex<()> = Mutex::new(());
    let _one = BUILD.lock().unwrap_or_else(|e| e.into_inner());
    let dir = root().join("examples/kotlin-bindgen/example");
    let stdout = run_script(&dir.join("run.sh"), &[mode]);
    let actual = stdout.find("== ").map_or(stdout.as_str(), |i| &stdout[i..]);
    let recorded = dir.join(recorded);
    if std::env::var_os("BLESS").is_some() {
        std::fs::write(&recorded, actual).unwrap();
        return;
    }
    assert_eq!(
        actual,
        std::fs::read_to_string(&recorded).unwrap_or_default()
    );
}

/// `examples/kotlin-bindgen/tests/runtime` in node: Kotlin exports called through
/// the bridge, for what the fixtures only compile. A tuple result pushes
/// its second slot through `tw:ret`, a thrown error goes out through
/// `set:E` (a foreign exception as the fallback arm), a future rejects
/// through `reject<E>`, an `Any` takes either empty, a `T?!` reads both
/// as null and writes `undefined`, a suspend lambda is a callback's or a parameter's
/// future, `T[]` and `arr<T>` copy into Kotlin arrays and lists, a
/// `{@slice mut view}` parameter the producer lowers is written into, a spread
/// parameter is a vararg, a task waits for a callback, an enum's function
/// arm is a Kotlin lambda, a future of a type parameter settles, host
/// type arguments stay typed, a fulfilled future whose value is no `T`
/// throws from `await` as its rejection enum, a cancelled future
/// rejects as its call does, an enum's function arm that returns a future
/// is a suspend lambda each way, a function JS gives under a `?!` is
/// called, and a Kotlin lambda is given where no parameter takes it: as an
/// arm of an enum's box (`WebAssembly`'s `ImportValue`), in a callback's
/// result, in an `Arr`, and as the value an export's future resolves with.
/// An enum's exported static is the app's function under the enum's name.
#[test]
fn kotlin_runtime() {
    if skipped(true) {
        return;
    }
    let dir = kotlin_dir().join("tests/runtime");
    let stdout = run_script(&dir.join("run.sh"), &[]);
    assert_eq!(
        stdout,
        "split(7) = [3,true]\nsplit(8) = [4,false]\ncheck(3) = 30\n\
         check(0) threw RangeError: busy\ncheck(1) threw Error: one\n\
         settle(true) = settled\nsettle(false) rejected RangeError: later\n\
         absent: true,true,false\nany nones: true,true,false\n\
         pairs: null,null,y undefined,x,undefined\nimported: true\ncounter: true 7\n\
         modes: [\"off\",5] 0 9\ndigits: [\"auto\",true,0,-1] 1,2,3,4\nadder: function 42 2\n\
         box nones: undefined undefined,null\nasync callback: 15\nmade: made!\n\
         bytes: 256\nhinted: 28\nwords: AB\njoin: a-b3\ncallback: soon\nlisten: a!nb\nattempt: attempted\n\
         generic: word 42 1\nmistaken: a TypeError, a TypeError\n\
         cancelled: rejected (stopped)\nimports: 42\nreply: 21 text\n\
         boxed callbacks: ab,Ba\nresolved callback: n4\ntail: true a bc\ntouch: a! none none\n\
         enum statics: 2 11\nspill empty: true\n"
    );
}

/// Sets `"error"` in place of what the language gives: an enum
/// declaration's `boxed`, a box's `boxed` and a future's `resolved`.
fn without_given(j: &mut Json, error: &str) {
    match j {
        Json::Obj(o) => {
            let key = match (s(get(o, "kind")).as_str(), s(get(o, "of")).as_str()) {
                ("enum", _) if get(o, "layout").is_some() => Some("boxed"),
                ("host", "box") => Some("boxed"),
                ("host", "future") => Some("resolved"),
                _ => None,
            };
            if let Some(key) = key {
                o.retain(|(k, _)| k != key);
                let e = Json::Obj(vec![("error".into(), Json::Str(error.into()))]);
                o.push((key.into(), e));
            }
            o.iter_mut().for_each(|(_, v)| without_given(v, error));
        }
        Json::Arr(xs) => xs.iter_mut().for_each(|x| without_given(x, error)),
        _ => {}
    }
}

/// What the generator writes for `lowered` under `target/kotlin-test/<name>`:
/// the members it leaves out, the typed bindings and the exports.
fn generated(name: &str, lowered: &Json) -> (BTreeSet<String>, String, String) {
    let generator = generator();
    let dir = work().join(name);
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let input = dir.join("lowered.json");
    std::fs::write(&input, lowered.pretty()).unwrap();
    let out = Command::new(&generator)
        .arg(&input)
        .arg(dir.join("out"))
        .args(["--package", "given"])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let read = |f: &str| std::fs::read_to_string(dir.join("out").join(f)).unwrap_or_default();
    (
        read("skipped.txt").lines().map(Into::into).collect(),
        read("given/Bindings.kt"),
        read("given/Exports.kt"),
    )
}

fn lowered(ir: &str) -> Json {
    let ir = ts_gen_abi::text::parse(ir).unwrap();
    ts_gen_abi::validate::validate(&ir).unwrap();
    json::lower(&ir, &kotlin_profile())
}

/// An arm named by a number keeps its sign and its point, and two arms
/// spelt as one Kotlin name are numbered.
#[test]
fn kotlin_number_arms_are_told_apart() {
    if skipped(false) {
        return;
    }
    let lowered = lowered(
        "ir 1;\n\nenum Open {\n  200;\n  -1;\n  1;\n  0.5;\n  @fallback Other(F64);\n}\n\n\
         enum Alike {\n  @js(\"a\") _0;\n  0;\n  @js(\"b\") _Neg1;\n  -1;\n}\n\n\
         open(): Open;\n\nalike(): Alike;\n",
    );
    let (skipped, bindings, _) = generated("number-arms", &lowered);
    assert_eq!(skipped, BTreeSet::new());
    for line in [
        "data object _200 : Open",
        "data object _Neg1 : Open",
        "data object _1 : Open",
        "data object _0_5 : Open",
        "    _0(1),\n    _02(2),\n    _Neg1(3),\n    _Neg12(4);",
    ] {
        assert!(bindings.contains(line), "no `{line}` in:\n{bindings}");
    }
}

/// Where `boxed` or `resolved` holds an `error`, the operation has no
/// layout: the enum's encoder and its box, the member that passes the box
/// and the export that resolves the future are left out, with its message.
#[test]
fn kotlin_given_error() {
    if skipped(false) {
        return;
    }
    let mut lowered = lowered(
        "ir 1;\n\nenum TimerHandler {\n  Str(str);\n  Fn(fn() -> Any);\n}\n\n\
         listeners(p: Arr<fn()>);\n\nexport tail(): future<fn()>;\n",
    );
    without_given(&mut lowered, "no layout here");
    let (skipped, bindings, _) = generated("given-error", &lowered);
    let want: BTreeSet<String> = ["listeners(Arr<fn()>)", "tail()", "box TimerHandler"]
        .iter()
        .map(|k| format!("{k}: no layout here"))
        .collect();
    assert_eq!(skipped, want);
    assert!(
        bindings.contains(
            "is TimerHandler.Fn -> throw UnsupportedOperationException(\"no layout here\")"
        ),
        "{bindings}"
    );
    assert!(!bindings.contains("fun listeners("), "{bindings}");
    assert!(!bindings.contains("TimerHandler.toJs()"), "{bindings}");
}

/// A `type interface` binds nothing: it is an interface with no member
/// where a type argument names it, and no declaration where none does,
/// but in a lib's bindings. A member keyed over one reads erased, as it
/// did.
#[test]
fn kotlin_type_interfaces_bind_nothing() {
    if skipped(false) {
        return;
    }
    let ir = "class Event {}\n\nclass CloseEvent extends Event {}\n\n\
              interface Record<V> {\n  @js(index)\n  at(key: str): V?;\n}\n\n\
              type interface SocketEventMap {\n  get close(): CloseEvent;\n  get open(): Event;\n}\n\n\
              type interface SignalMap {\n  get halt(): Event;\n}\n\n\
              class EventTarget<M: Record<Event> = Record<Event>> {\n  \
              addEventListener<K in keyof M>(type: K, handler: fn(M[K] = Event));\n}\n\n\
              class Socket extends EventTarget<SocketEventMap> {\n  new(url: str);\n}\n\n\
              listen<K in keyof SignalMap>(type: K, handler: fn(SignalMap[K] = Event));\n";
    let (skipped, bindings, _) = generated("type-interface", &lowered(&format!("ir 1;\n\n{ir}")));
    assert_eq!(skipped, BTreeSet::new());
    for line in [
        "external interface SocketEventMap : JsAny\n\nexternal interface EventTarget<",
        "external interface Socket : EventTarget<SocketEventMap>\n",
        "fun <M : JsAny?> EventTarget<M>.addEventListener(type: String, handler: (Event) -> Unit) {\n",
        "fun listen(type: String, handler: (Event) -> Unit) {\n",
    ] {
        assert!(
            bindings.contains(line),
            "no `{}` in:\n{bindings}",
            line.trim()
        );
    }
    for text in ["SocketEventMap.", "SocketEventMap(", "interface SignalMap"] {
        assert!(!bindings.contains(text), "`{text}` in:\n{bindings}");
    }
    let lib = lowered(&format!("ir 1;\nlib maps;\n\n{ir}"));
    let (_, bindings, _) = generated("type-interface-lib", &lib);
    let unnamed = "external interface SignalMap : JsAny\n";
    assert!(bindings.contains(unnamed), "no `{unnamed}` in:\n{bindings}");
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
            Decl::Struct(s) => {
                meta(&mut s.meta);
                s.fields.iter_mut().for_each(|f| meta(&mut f.meta));
            }
        }
    }
}

/// `@feature` and `@deprecated` state no ABI. The lowered JSON has them on
/// every declaration, member and arm, as `"features"` and `"deprecated"`,
/// and what is generated from it is what the IR without them generates,
/// with an `@Deprecated` on each deprecated declaration Kotlin has: no
/// `"features"` is read. The bindings name what they deprecate, so they
/// suppress the warning of their own uses.
#[test]
fn kotlin_deprecated_is_an_annotation() {
    if skipped(false) {
        return;
    }
    let path = root().join("examples/zena-bindgen/tests/fixtures/deprecated.tw");
    let src = std::fs::read_to_string(path).unwrap();
    let stated = lowered(&src);
    let json = stated.pretty();
    assert!(json.contains("\"features\": [") && json.contains("\"deprecated\": {"));
    let mut ir = ts_gen_abi::text::parse(&src).unwrap();
    unstate(&mut ir.items);
    let bare = lowered(&ts_gen_abi::text::print(&ir));
    let json = bare.pretty();
    assert!(!json.contains("\"features\"") && !json.contains("\"deprecated\""));
    let out = |name: &str, lowered: &Json| {
        let (skipped, ..) = generated(name, lowered);
        assert_eq!(skipped, BTreeSet::new());
        let dir = work().join(name).join("out");
        let mut out = BTreeMap::new();
        files(&dir, &dir, &mut out);
        out
    };
    let stated = out("deprecated-stated", &stated);
    let bare = out("deprecated-bare", &bare);
    assert!(stated.keys().eq(bare.keys()));
    const BINDINGS: &str = "given/Bindings.kt";
    for (file, text) in &stated {
        let diff = similar::TextDiff::from_lines(bare[file].as_str(), text.as_str());
        for c in diff.iter_all_changes() {
            let line = c.value().trim();
            match c.tag() {
                similar::ChangeTag::Equal => {}
                similar::ChangeTag::Delete => panic!("{file}: `{line}` is only without"),
                similar::ChangeTag::Insert => assert!(
                    file == BINDINGS
                        && (line == "@file:Suppress(\"DEPRECATION\")"
                            || ["@Deprecated(\"", "@get:Deprecated(\"", "@set:Deprecated(\""]
                                .iter()
                                .any(|a| line.starts_with(a))),
                    "{file}: `{line}` is no annotation"
                ),
            }
        }
    }
    let bindings = &stated[BINDINGS];
    for line in [
        "@file:Suppress(\"DEPRECATION\")\n@file:OptIn(",
        " */\n@Deprecated(\"Use `Store`.\")\nexternal interface Database : JsAny",
        "@Deprecated(\"Deprecated\")\nexternal interface Statement : JsAny",
        "@Deprecated(\"Deprecated\")\nfun Database(name: String): Database {",
        " */\n@Deprecated(\"Use `prepare` and `run`.\")\nfun Database.exec(",
        "@Deprecated(\"Pass the queries as one list.\")\nfun Database.batch(first: String, ",
        "@get:Deprecated(\"Use `label`.\")\n@set:Deprecated(\"Deprecated\")\nvar Database.name: String",
        "@set:Deprecated(\"A label is fixed.\")\nvar Database.label: String",
        "@Deprecated(\"Use `Store`.\")\nobject DatabaseStatic {",
        "    @Deprecated(\"Use the constructor.\")\n    fun open(",
        "@Deprecated(\"Use the `tools` module.\")\nobject Tools {",
        "@Deprecated(\"Use `f64`.\")\ntypealias RowId = Double",
        "@Deprecated(\"Use `Level`.\")\nenum class Mode(val index: Int) {",
        "    @Deprecated(\"Use `Write`.\")\n    Read(1),\n    Write(2);",
        "@Deprecated(\"Deprecated\")\nvalue class Level(val value: Int) {",
        "        @Deprecated(\"Use `High`.\")\n        val Low = Level(1)",
        "@Deprecated(\"Use `str`.\")\nsealed interface Value {",
        "    @Deprecated(\"Use `Text`.\")\n    data class Number(val value: Double) : Value",
        "    @Deprecated(\"Deprecated\")\n    data object None : Value",
        "@Deprecated(\"Use `new Database`.\")\nfun open(name: String): Database {",
        "@get:Deprecated(\"Deprecated\")\n@set:Deprecated(\"The version is fixed.\")\nvar version: String",
        "@Deprecated(\"A write flushes.\")\nfun write(value: String, flush: Boolean) =",
        // A note is one literal, whatever it holds.
        "@Deprecated(\"Use `write`:\\n\\tit takes a \\\"\\$value\\\" too.\")\nfun flush() {",
        // A constant, in each place Kotlin declares one.
        "     */\n    @Deprecated(\"Use `size`.\")\n    const val MAX_SIZE: UInt = 1024u",
        "    @Deprecated(\"Deprecated\")\n    const val PAGES: UShort = 16u\n\n    const val PAGE_SIZE: UShort = 4096u",
        "    @Deprecated(\"Lines wrap.\")\n    const val WIDTH: UByte = 80u\n\n    const val INDENT: UByte = 2u",
        "        @Deprecated(\"Count the arms.\")\n        const val MODES: UByte = 2u",
        " */\n@Deprecated(\"Use `version`.\")\nconst val REVISION: Double = 3.0",
        "@Deprecated(\"Deprecated\")\nconst val EPOCH: Int = -1",
    ] {
        assert!(bindings.contains(line), "no `{line}` in:\n{bindings}");
    }
    assert!(bindings.contains("}\n\nfun Database.batch(queries: "));
}

/// An arm has one Kotlin type both ways. A function that returns a future
/// is a `suspend` function where Kotlin provides it, so the arm holds
/// that, and one from JS is adapted to it: workers-types'
/// `TailEventHandlerType`, whose arm is then passed to JS through its
/// trampoline, alone too. Where JS may return no future and the value has
/// no none, the arm stays as JS gives it, and isn't passed.
#[test]
fn kotlin_arm_holds_suspend_function() {
    if skipped(false) {
        return;
    }
    let lowered = lowered(
        "ir 1;\n\nnamespace TailStream {\n  interface TailEvent {}\n\n  interface TailEventHandlerObject {}\n\n  \
         enum TailEventHandlerType {\n    TailEventHandler(fn(TailEvent) -> future<unit>?);\n    \
         TailEventHandlerObject(TailEventHandlerObject);\n  }\n}\n\n\
         enum Loader {\n  Load(fn() -> future<str>?);\n  Name(str);\n}\n\n\
         tail(handler: TailStream.TailEventHandlerType);\n\nload(loader: Loader);\n",
    );
    let (skipped, bindings, exports) = generated("arm-held", &lowered);
    assert_eq!(skipped, BTreeSet::new());
    for line in [
        "data class TailEventHandler(val value: suspend (given.TailEvent) -> Unit) : TailEventHandlerType",
        "is TailEventHandlerType.TailEventHandler -> TailEventHandlerTypeWire(1, v.value.toJsReference())",
        "TailEventHandlerType.TailEventHandler({ a0 -> g",
        "is TailEventHandlerType.TailEventHandlerObject -> TailEventHandlerTypeWire(2, v.value)",
        "fun tail(handler: suspend (TailEvent) -> Unit) = tail(TailEventHandlerType.TailEventHandler(handler))",
        "data class Load(val value: () -> tsgen.runtime.Future<String>?) : Loader",
        "is Loader.Load -> throw UnsupportedOperationException(\
         \"`fn()->future<str>?` is `() -> tsgen.runtime.Future<String>?` from JS, \
         and `suspend () -> String` from Kotlin\")",
        "fun load(loader: String) = load(Loader.Name(loader))",
    ] {
        assert!(bindings.contains(line), "no `{line}` in:\n{bindings}");
    }
    assert!(!bindings.contains("fun load(loader: suspend"), "{bindings}");
    let trampoline = "@JsName(\"tw:call:fn(TailStream.TailEvent)->future<unit>?\")";
    assert!(
        exports.contains(trampoline),
        "no `{trampoline}` in:\n{exports}"
    );
}

/// A `T?!` has no declaration, so its encoder and its decoder are each
/// written from what its members name: lib.dom's `ontouchstart` under
/// `--strict-nullable`, a getter of a function from JS, which is decoded
/// though nothing can encode it. Met both ways it is each way's: the
/// function Kotlin gives is encoded, whichever its members meet first.
#[test]
fn kotlin_nested_callback_each_way() {
    if skipped(false) {
        return;
    }
    let decls = "ir 1;\n\nclass TouchEvent {}\n\ninterface GlobalEventHandlers {\n";
    let get = "  get ontouchstart(): (fn(TouchEvent) -> Any)?!;\n";
    let take = "  listen(listener: (fn(TouchEvent) -> Any)?!);\n";
    let decoder =
        "fun decodeNested__fn_TouchEvent_Any(arm: Int, s0: JsAny?): ((TouchEvent) -> JsAny?)? =";
    let encoder = "fun encodeNested__fn_TouchEvent_Any(v: ((TouchEvent) -> JsAny?)?): Nested__fn_TouchEvent_AnyWire =";
    for (name, members, written) in [
        ("nested-get", [get, ""], vec![decoder]),
        ("nested-take", [take, ""], vec![encoder]),
        ("nested-get-take", [get, take], vec![decoder, encoder]),
        ("nested-take-get", [take, get], vec![decoder, encoder]),
    ] {
        let lowered = lowered(&format!("{decls}{}{}}}\n", members[0], members[1]));
        let (skipped, bindings, exports) = generated(name, &lowered);
        assert_eq!(skipped, BTreeSet::new(), "{name}");
        for f in [decoder, encoder] {
            assert_eq!(
                bindings.contains(f),
                written.contains(&f),
                "{name}: `{f}` in:\n{bindings}"
            );
        }
        let trampoline = "@JsName(\"tw:call:fn(TouchEvent)->Any\")";
        assert_eq!(
            exports.contains(trampoline),
            written.contains(&encoder),
            "{name}: {exports}"
        );
    }
}

/// `kotlin-bindgen link`: the imports the links files list are renamed,
/// whatever kinds of import sit between them, and nothing else changes.
#[test]
fn kotlin_link() {
    if skipped(false) {
        return;
    }
    let generator = generator();
    let dir = work().join("link");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let p = |f: &str| dir.join(f);
    let link = |args: &[&Path]| {
        let out = Command::new(&generator)
            .arg("link")
            .args(args)
            .output()
            .unwrap();
        match out.status.success() {
            true => Ok(()),
            false => Err(String::from_utf8_lossy(&out.stderr).into_owned()),
        }
    };
    let imports = |wasm: &[u8]| {
        let mut out = Vec::new();
        for payload in wasmparser::Parser::new(0).parse_all(wasm) {
            if let wasmparser::Payload::ImportSection(r) = payload.unwrap() {
                for i in r.into_imports() {
                    let i = i.unwrap();
                    out.push((i.module.to_string(), i.name.to_string()));
                }
            }
        }
        out
    };

    let wasm = wat::parse_str(
        r#"(module
  (type $s (struct))
  (import "js_code" "kotlin.println" (func (param externref)))
  (import "env" "table" (table 1 2 funcref))
  (import "env" "refs" (table 0 (ref null $s)))
  (import "env" "memory" (memory 1))
  (import "env" "big" (memory i64 1 2))
  (import "env" "count" (global (mut i32)))
  (import "env" "any" (global (ref null any)))
  (import "env" "tag" (tag (param i32)))
  (import "js_code" "app.flat.Request_get_url" (func $url (param externref) (result externref)))
  (import "js_code" "app.flat.dropped" (func (param i32)))
  (func (export "f") (param externref) (result externref) (call $url (local.get 0)))
  (@custom "name-ish" "kept")
)"#,
    )
    .unwrap();
    std::fs::write(p("in.wasm"), &wasm).unwrap();
    // A key long enough for a two-byte length.
    let long = "k".repeat(200);
    std::fs::write(
        p("a.tsv"),
        "js_code\tapp.flat.Request_get_url\ttw:js/global\tRequest#get:url()\n\njs_code\tapp.flat.gone\ttw:js/global\tgone()\n",
    )
    .unwrap();
    std::fs::write(
        p("b.tsv"),
        format!("js_code\tapp.flat.dropped\ttw:js/global\t{long}\n"),
    )
    .unwrap();
    link(&[
        &p("in.wasm"),
        &p("a.tsv"),
        &p("b.tsv"),
        Path::new("-o"),
        &p("out.wasm"),
    ])
    .unwrap();
    let out = std::fs::read(p("out.wasm")).unwrap();
    wasmparser::Validator::new_with_features(wasmparser::WasmFeatures::all())
        .validate_all(&out)
        .unwrap();
    let mut want = imports(&wasm);
    want[8] = ("tw:js/global".into(), "Request#get:url()".into());
    want[9] = ("tw:js/global".into(), long.clone());
    assert_eq!(imports(&out), want);

    // Everything but the import names is unchanged.
    std::fs::write(
        p("back.tsv"),
        format!(
            "tw:js/global\tRequest#get:url()\tjs_code\tapp.flat.Request_get_url\n\
             tw:js/global\t{long}\tjs_code\tapp.flat.dropped\n"
        ),
    )
    .unwrap();
    link(&[
        &p("out.wasm"),
        &p("back.tsv"),
        Path::new("-o"),
        &p("back.wasm"),
    ])
    .unwrap();
    assert_eq!(std::fs::read(p("back.wasm")).unwrap(), wasm);

    let links = |name: &str, text: &str| {
        std::fs::write(p(name), text).unwrap();
        link(&[&p("in.wasm"), &p(name), Path::new("-o"), &p("bad.wasm")])
    };
    let e = links("two.tsv", "js_code\tonly-two\n").unwrap_err();
    assert!(
        e.contains("line 1: expected 4 tab-separated fields, got 2"),
        "{e}"
    );
    let e = links("both.tsv", "js_code\ta\tm\tx\njs_code\ta\tm\ty\n").unwrap_err();
    assert!(e.contains("line 2"), "{e}");
    links("same.tsv", "js_code\ta\tm\tx\njs_code\ta\tm\tx\n").unwrap();
    let e = link(&[&p("a.tsv"), &p("a.tsv"), Path::new("-o"), &p("bad.wasm")]).unwrap_err();
    assert!(e.contains("not a Wasm module"), "{e}");
    let e = link(&[&p("in.wasm"), &p("a.tsv")]).unwrap_err();
    assert!(e.contains("usage:"), "{e}");
    // A section size and a name length that overflow past the end of the module.
    for body in [
        &[0, 0xff, 0xff, 0xff, 0xff, 0x07][..],
        &[2, 6, 1, 0xff, 0xff, 0xff, 0xff, 0x07],
    ] {
        let mut cut = b"\0asm\x01\0\0\0".to_vec();
        cut.extend_from_slice(body);
        std::fs::write(p("cut.wasm"), cut).unwrap();
        let e = link(&[&p("cut.wasm"), &p("a.tsv"), Path::new("-o"), &p("bad.wasm")]).unwrap_err();
        assert!(e.contains("the module ends early"), "{e}");
    }
}

/// A build-and-run script's stdout, with the generator built.
fn run_script(script: &Path, args: &[&str]) -> String {
    generator();
    let out = Command::new(script)
        .args(args)
        .env("TSGEN_KOTLIN_BUILT", "1")
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&out.stdout).into_owned();
    assert!(
        out.status.success(),
        "{}:\n{stdout}{}",
        script.display(),
        String::from_utf8_lossy(&out.stderr)
    );
    stdout
}
