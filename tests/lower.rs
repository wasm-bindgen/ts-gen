//! Producer tests: `.d.ts` → IR.
//!
//! Every `.d.ts` in `tests/fixtures/` and `tests/lower/` is lowered and
//! compared against the IR beside it (`<name>.tw`), headed by its
//! diagnostics as `//` comments: those of the parse, then the lowering's.
//! Every IR must print, read back equal, and pass strict validation.
//!
//! A fixture of `tests/fixtures/` is lowered as `ts-gen --lang
//! wasm-bindgen` lowers it, against std, and its IR's first line holds
//! the arguments the generator is then run with: the `--lib-name`, and
//! the fixture's own with each `--export` of a file as the globals that
//! file declares. The generator's tests start from these files
//! (`wasm-bindgen/tests/snapshot.rs`, `integration-tests/build.rs`), and
//! none reads a `.d.ts`. A fixture of `tests/lower/` is lowered as
//! `ts-gen --ir` lowers it, against the libs it names, for the generators
//! that take any IR. `dom/dom.d.ts` is lowered as a fixture of
//! `tests/fixtures/` is, into `dom/dom.tw`: the whole of TypeScript's
//! `lib.dom.d.ts`, which no snapshot test renders.
//!
//! Fixtures take `//! @ts-gen` directives: `--lib-name`, `--input`,
//! `--annotate`, `--attr`, `--provides`, `--no-cancel`, `--strict-nullable`,
//! `--bound` and `--with` are the producer's, and any other argument is
//! the generator's. To update snapshots after intentional changes:
//!
//! ```sh
//! BLESS=1 cargo test --test lower
//! ```

use std::path::{Path, PathBuf};

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).to_path_buf()
}

/// The fixtures of `tests/fixtures/` lowered under `--strict-nullable`
/// too, into `<name>.strict.tw`.
const STRICT: &[&str] = &["node-nullable", "nullability", "optional-reads"];

/// The first line of an IR the Rust generator takes, before its
/// arguments.
const GENERATOR: &str = "// ts-gen-wasm-bindgen";

#[derive(Default)]
struct Directives {
    lib_name: Option<String>,
    inputs: Vec<PathBuf>,
    annotate: Vec<PathBuf>,
    attrs: Vec<String>,
    provides: Vec<String>,
    opts: ts_gen::lower::Options,
    /// The arguments that aren't the producer's, as written.
    generator: Vec<String>,
}

fn directives(fixture: &Path) -> Directives {
    let src = std::fs::read_to_string(fixture).unwrap();
    let mut d = Directives::default();
    for line in src.lines() {
        let Some(rest) = line.trim().strip_prefix("//! @ts-gen ") else {
            continue;
        };
        let mut args = rest.split_whitespace();
        while let Some(flag) = args.next() {
            match flag {
                "--lib-name" => d.lib_name = args.next().map(Into::into),
                "--input" => d.inputs.extend(args.next().map(|p| root().join(p))),
                "--annotate" => d.annotate.extend(args.next().map(|p| root().join(p))),
                "--provides" => d.provides.extend(args.next().map(|s| {
                    let path = root().join(s);
                    if path.is_file() {
                        path.to_string_lossy().into_owned()
                    } else {
                        s.to_string()
                    }
                })),
                "--attr" => d.attrs.extend(args.next().map(Into::into)),
                "--no-cancel" => d.opts.cancel = false,
                "--strict-nullable" => d.opts.strict_nullable = true,
                "--with" => d.opts.with.extend(args.next().map(|p| {
                    let src = std::fs::read_to_string(root().join(p)).unwrap();
                    ts_gen_abi::text::parse(&src).unwrap()
                })),
                "--bound" => d
                    .opts
                    .bounds
                    .extend(args.next().map(|b| ts_gen::lower::parse_bound(b).unwrap())),
                other => d.generator.push(other.into()),
            }
        }
    }
    d
}

/// How a fixture is lowered: as `ts-gen --lang wasm-bindgen` does, for
/// the generator it then runs, or as `ts-gen --ir` does.
#[derive(Clone, Copy, PartialEq)]
enum For {
    Generator,
    Ir,
}

/// The IR text of `fixture`, headed by its diagnostics, or what's wrong
/// with it.
fn produce(fixture: &Path, to: For, strict: bool) -> Result<String, String> {
    let mut d = directives(fixture);
    d.opts.strict_nullable |= strict;
    if to == For::Generator {
        d.opts
            .with
            .push(ts_gen_abi::text::parse(ts_gen_abi::STD_IR).unwrap());
    } else if !d.generator.is_empty() {
        return Err(format!("`{}` is no option of `--ir`", d.generator[0]));
    }
    let mut files = vec![fixture.to_path_buf()];
    files.extend(d.inputs);
    let attrs = ts_gen::parse::attr::parse_all(&d.attrs)?;
    let load = ts_gen::input::Load {
        lib_name: d.lib_name.as_deref(),
        annotate: &d.annotate,
        attrs: &attrs,
    };
    let (module, mut gctx) = ts_gen::input::load(&files, &load).map_err(|e| e.to_string())?;
    d.opts.once.extend(ts_gen::parse::attr::once_paths(&attrs));
    for spec in &d.provides {
        let p = ts_gen::provides::resolve(spec, &module, &mut gctx).map_err(|e| e.to_string())?;
        d.opts.provides.fns.extend(p.fns);
        d.opts.provides.classes.extend(p.classes);
    }
    let lowered = ts_gen::lower::lower_with(&module, &gctx, &d.opts);
    ts_gen::input::report_errors(&lowered, &mut gctx, &load).map_err(|e| e.to_string())?;
    let text = ts_gen_abi::text::print(&lowered.ir);
    let back = ts_gen_abi::text::parse(&text).map_err(|e| format!("{e}\n{text}"))?;
    if back != lowered.ir {
        let first = first_difference(&lowered.ir.items, &back.items);
        return Err(format!("printed IR reads back differently: {first}"));
    }
    let checks = ts_gen_abi::validate::Options {
        libs: &d.opts.with,
        ..Default::default()
    };
    if let Err(errors) = ts_gen_abi::validate::validate_with(&lowered.ir, checks) {
        let errors: Vec<String> = errors.iter().map(|e| e.to_string()).collect();
        return Err(format!("{}\n{text}", errors.join("\n")));
    }
    let mut out = String::new();
    if to == For::Generator {
        let mut args: Vec<String> = Vec::new();
        if let Some(name) = &d.lib_name {
            args.extend(["--lib-name".into(), name.clone()]);
        }
        let globals = ts_gen::input::file_globals(&module, &gctx, &lowered.ir, &d.opts.with);
        args.extend(export_globals(&d.generator, &globals)?);
        out.push_str(format!("{GENERATOR} {}", args.join(" ")).trim_end());
        out.push('\n');
    }
    for line in parse_diagnostics(&gctx) {
        out.push_str(&format!("// parse {line}\n"));
    }
    for diag in &lowered.diagnostics {
        out.push_str(&format!("// {}\n", diag.replace('\n', "\n// ")));
    }
    out.push_str(&text);
    Ok(out)
}

/// The generator's arguments, as `ts-gen` passes them: each `--export`
/// value that names a file is the globals the file declares.
fn export_globals(
    args: &[String],
    globals: &[(PathBuf, Vec<ts_gen_abi::ir::Path>)],
) -> Result<Vec<String>, String> {
    let mut out = Vec::new();
    let mut args = args.iter().peekable();
    let (mut given, mut kept) = (false, false);
    while let Some(arg) = args.next() {
        if arg != "--export" && arg != "-E" {
            out.push(arg.clone());
            continue;
        }
        given = true;
        let mut values = Vec::new();
        while let Some(value) = args.next_if(|a| !a.starts_with('-')) {
            let file = root().join(value);
            if !file.exists() {
                values.push(value.clone());
                continue;
            }
            let file = file.canonicalize().unwrap_or(file);
            let globals = globals.iter().filter(|(path, _)| *path == file);
            let paths = globals.flat_map(|(_, paths)| paths);
            values.extend(paths.map(ts_gen_abi::text::print_path));
        }
        if !values.is_empty() {
            kept = true;
            out.push(arg.clone());
            out.extend(values);
        }
    }
    match given && !kept {
        true => Err("--export: the files named declare no global".into()),
        false => Ok(out),
    }
}

/// The parse's warnings and errors, each once with how often it occurs:
/// the parse reports each occurrence, without a location.
fn parse_diagnostics(gctx: &ts_gen::context::GlobalContext) -> Vec<String> {
    use ts_gen::util::diagnostics::DiagnosticLevel;
    let mut lines: Vec<(String, usize)> = Vec::new();
    for d in &gctx.diagnostics.diagnostics {
        let level = match d.level {
            DiagnosticLevel::Error => "error",
            DiagnosticLevel::Warning => "warning",
            DiagnosticLevel::Info => continue,
        };
        let line = format!("{level}: {}", d.message.replace('\n', " "));
        match lines.iter_mut().find(|(l, _)| *l == line) {
            Some((_, n)) => *n += 1,
            None => lines.push((line, 1)),
        }
    }
    let lines = lines.into_iter();
    lines.map(|(line, n)| format!("(x{n}) {line}")).collect()
}

/// The first item that reads back differently, in its debug form.
fn first_difference(a: &[ts_gen_abi::ir::Decl], b: &[ts_gen_abi::ir::Decl]) -> String {
    use ts_gen_abi::ir::Decl;
    for (x, y) in a.iter().zip(b) {
        if x == y {
            continue;
        }
        match (x, y) {
            (Decl::Namespace(x), Decl::Namespace(y)) => {
                return first_difference(&x.items, &y.items)
            }
            (Decl::Module(x), Decl::Module(y)) if x.items != y.items => {
                return first_difference(&x.items, &y.items)
            }
            (Decl::Class(x), Decl::Class(y)) => {
                for (m, n) in x.members.iter().zip(&y.members) {
                    if m != n {
                        return format!("{}: {m:?}\n  reads back as {n:?}", x.name);
                    }
                }
            }
            _ => {}
        }
        return format!("{x:?}\n  reads back as {y:?}");
    }
    format!("{} items read back as {}", a.len(), b.len())
}

/// The files of `dir` whose name ends in `suffix`, as their name before
/// it.
fn stems(dir: &Path, suffix: &str) -> Vec<String> {
    let mut stems: Vec<String> = std::fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .filter_map(|name| name.strip_suffix(suffix).map(String::from))
        .collect();
    stems.sort();
    stems
}

/// An IR snapshot: its file, the fixture it is lowered from, and how.
struct Snapshot {
    path: PathBuf,
    fixture: PathBuf,
    to: For,
    strict: bool,
}

fn snapshot_list() -> Vec<Snapshot> {
    // The web platform's declarations, lowered as a fixture is.
    let mut out = vec![Snapshot {
        path: root().join("dom/dom.tw"),
        fixture: root().join("dom/dom.d.ts"),
        to: For::Generator,
        strict: false,
    }];
    for (dir, to) in [("tests/fixtures", For::Generator), ("tests/lower", For::Ir)] {
        let dir = root().join(dir);
        for name in stems(&dir, ".d.ts") {
            let fixture = dir.join(format!("{name}.d.ts"));
            let mut push = |file: String, strict| {
                out.push(Snapshot {
                    path: dir.join(file),
                    fixture: fixture.clone(),
                    to,
                    strict,
                })
            };
            push(format!("{name}.tw"), false);
            if to == For::Generator && STRICT.contains(&name.as_str()) {
                push(format!("{name}.strict.tw"), true);
            }
        }
    }
    out
}

#[test]
fn snapshots() {
    let bless = std::env::var_os("BLESS").is_some();
    let list = snapshot_list();
    let produced: Vec<Result<String, String>> = std::thread::scope(|s| {
        let runs: Vec<_> = list
            .iter()
            .map(|snap| s.spawn(|| produce(&snap.fixture, snap.to, snap.strict)))
            .collect();
        runs.into_iter().map(|run| run.join().unwrap()).collect()
    });
    let mut failures = Vec::new();
    for (snap, actual) in list.iter().zip(produced) {
        let name = snap.path.file_name().unwrap().to_string_lossy();
        let actual = match actual {
            Ok(text) => text,
            Err(e) => {
                let head: Vec<&str> = e.lines().take(12).collect();
                failures.push(format!("{name}: {}", head.join("\n")));
                continue;
            }
        };
        if bless {
            std::fs::write(&snap.path, &actual).unwrap();
            continue;
        }
        let expected = std::fs::read_to_string(&snap.path).unwrap_or_default();
        if expected != actual {
            let diff = similar::TextDiff::from_lines(&expected, &actual);
            failures.push(format!(
                "{name}: snapshot differs (BLESS=1 to update)\n{}",
                diff.unified_diff().context_radius(2)
            ));
        }
    }
    // An IR whose fixture is gone, or is no longer lowered that way.
    for dir in ["tests/fixtures", "tests/lower"] {
        let dir = root().join(dir);
        for name in stems(&dir, ".tw") {
            let path = dir.join(format!("{name}.tw"));
            if !list.iter().any(|snap| snap.path == path) {
                failures.push(format!("{}: no fixture lowers to it", path.display()));
            }
        }
    }
    assert!(failures.is_empty(), "\n{}", failures.join("\n\n"));
}

/// The README's library example, `parse_source` then `lower_with` against
/// std, gives the IR the CLI's reading of the file does.
#[test]
fn library_api_matches_the_cli() {
    let fixture = root().join("tests/fixtures/inline-return.d.ts");
    let source = std::fs::read_to_string(&fixture).unwrap();
    let (module, gctx) = ts_gen::parse_source(&source, None).unwrap();
    let options = ts_gen::lower::Options {
        with: vec![ts_gen_abi::text::parse(ts_gen_abi::STD_IR).unwrap()],
        ..Default::default()
    };
    let ir = ts_gen::lower::lower_with(&module, &gctx, &options).ir;
    let snapshot = std::fs::read_to_string(fixture.with_file_name("inline-return.tw")).unwrap();
    assert!(
        ir == ts_gen_abi::text::parse(&snapshot).unwrap(),
        "the library's IR differs from tests/fixtures/inline-return.tw"
    );
}

/// `--attr` states what a side file does: the same tags at the same
/// paths lower to the same IR.
#[test]
fn attr_matches_a_side_file() {
    let input = root().join("tests/lower/annotate.d.ts");
    let side = r#"
        interface Response {
          /** @tw-abi u16 */
          readonly status: number;
          readonly url: string;
          /** @retype */
          readonly body: ReadableStream<Uint8Array> | null;
          /** @throws {TypeError} */
          clone(): Response;
        }
        declare abstract class Cache {
          /** @tw-abi ttl: u32 */
          put(url: string, ttl?: number): Promise<void>;
        }
        interface Bucket {
          /** @param data {@slice view} */
          upload(key: string, data: any): Promise<void>;
        }
        /** @tw-abi i32 */
        declare function setTimeout(callback: () => void, ms?: number): number;
    "#;
    let attrs = ts_gen::parse::attr::parse_all(&[
        "Response.status=abi(u16),Response.status=readonly,Response.url=readonly".into(),
        "Response.body=retype(ReadableStream<Uint8Array> | null),Response.body=readonly".into(),
        "Response.clone=throws(TypeError),Cache.put.ttl=abi(u32)".into(),
        "Bucket.upload.data=slice(view),setTimeout=abi(i32)".into(),
    ])
    .unwrap();
    let lower = |apply: &dyn Fn(&mut ts_gen::context::GlobalContext, &ts_gen::ir::Module)| {
        let (module, mut gctx) = ts_gen::parse(&[&input], None).unwrap();
        apply(&mut gctx, &module);
        let opts = ts_gen::lower::Options::default();
        ts_gen_abi::text::print(&ts_gen::lower::lower_with(&module, &gctx, &opts).ir)
    };
    let by_side = lower(&|gctx, module| {
        let (s, sgctx) = ts_gen::parse_source(side, None).unwrap();
        let errors = ts_gen::parse::annotate::apply(gctx, module, &s, &sgctx);
        assert!(errors.is_empty(), "{errors:?}");
    });
    let by_attr = lower(&|gctx, module| {
        let errors = ts_gen::parse::attr::apply(gctx, module, &attrs, None);
        assert!(errors.is_empty(), "{errors:?}");
    });
    let plain = lower(&|_, _| {});
    assert_ne!(by_attr, plain);
    assert_eq!(by_attr, by_side);
}

/// The enums of `items`, or else its classes and interfaces, each as the
/// path that names it from anywhere.
fn decl_paths(
    items: &[ts_gen_abi::ir::Decl],
    enums: bool,
    base: &ts_gen_abi::ir::Base,
    ns: &mut Vec<String>,
    out: &mut Vec<ts_gen_abi::ir::Path>,
) {
    use ts_gen_abi::ir::{Base, Decl, Path};
    for d in items {
        let name = match d {
            Decl::Namespace(n) => {
                ns.push(n.name.clone());
                decl_paths(&n.items, enums, base, ns, out);
                ns.pop();
                continue;
            }
            Decl::Module(m) => {
                let base = Base::Module(m.spec.clone());
                decl_paths(&m.items, enums, &base, &mut Vec::new(), out);
                continue;
            }
            Decl::Enum(e) if enums => &e.name,
            Decl::Class(c) if !enums => &c.name,
            Decl::Enum(_) | Decl::Class(_) | Decl::Member(_) | Decl::Alias(_) => continue,
        };
        let mut segments = ns.clone();
        segments.push(name.clone());
        out.push(Path {
            base: base.clone(),
            segments,
        });
    }
}

/// An `instance` that names an interface is that interface's test, so
/// the interface has one: no fixture's IR tests a value as an interface
/// with none, which is no class to be an instance of.
#[test]
fn an_instance_names_no_interface_without_one() {
    // Blessing writes the IRs this reads.
    if std::env::var_os("BLESS").is_some() {
        return;
    }
    use ts_gen_abi::instance::{self, Head};
    use ts_gen_abi::ir::Base;
    use ts_gen_abi::resolve::Context;
    let std = ts_gen_abi::text::parse(ts_gen_abi::STD_IR).unwrap();
    let dir = root().join("tests/fixtures");
    let (mut untested, mut tests) = (Vec::new(), 0);
    for name in stems(&dir, ".tw") {
        let src = std::fs::read_to_string(dir.join(format!("{name}.tw"))).unwrap();
        let ir = ts_gen_abi::text::parse(&src).unwrap();
        let keys = ts_gen_abi::key::Keys::with_libs(&ir, &[&std]);
        let mut paths = Vec::new();
        decl_paths(&ir.items, false, &Base::Root, &mut Vec::new(), &mut paths);
        for path in paths {
            let Some(alts) = instance::of_type(&keys.symbols, &path, &Context::default()) else {
                continue;
            };
            tests += 1;
            for alt in alts {
                if let Some(Head::Interface(of)) = alt.head {
                    untested.push(format!(
                        "{name}.tw: `{}` is tested as `{}`",
                        ts_gen_abi::text::print_path(&path),
                        ts_gen_abi::text::print_path(&of)
                    ));
                }
            }
        }
    }
    assert!(tests > 100, "{tests} tests read");
    assert_eq!(untested, [] as [&str; 0]);
}

/// An arm of a class or an interface that is listed after one whose test
/// takes every value it is for is never read. No enum of a fixture's IR
/// lists one so in silence: the two are warned of as arms that can't be
/// told apart, the later as one that reads as an earlier arm, or the
/// enum as one no order of reads.
#[test]
fn an_arm_another_takes_every_value_of_is_warned_of() {
    // Blessing writes the IRs this reads.
    if std::env::var_os("BLESS").is_some() {
        return;
    }
    use ts_gen_abi::instance::{self, Alt};
    use ts_gen_abi::ir::{Base, JsEntries, Type};
    use ts_gen_abi::resolve::{Context, TypeDecl};
    use ts_gen_abi::{enums, union};
    let std = ts_gen_abi::text::parse(ts_gen_abi::STD_IR).unwrap();
    let dir = root().join("tests/fixtures");
    let (mut silent, mut arms) = (Vec::new(), 0);
    for name in stems(&dir, ".tw") {
        let src = std::fs::read_to_string(dir.join(format!("{name}.tw"))).unwrap();
        let ir = ts_gen_abi::text::parse(&src).unwrap();
        let keys = ts_gen_abi::key::Keys::with_libs(&ir, &[&std]);
        let symbols = &keys.symbols;
        let mut paths = Vec::new();
        decl_paths(&ir.items, true, &Base::Root, &mut Vec::new(), &mut paths);
        for path in paths {
            let e = enums::resolve(symbols, &path, &Context::default()).unwrap();
            let enum_name = ts_gen_abi::key::location(e.loc.as_ref().unwrap());
            let Ok(flat) = enums::flatten(symbols, e) else {
                continue;
            };
            if flat.shape != enums::Shape::Payload {
                continue;
            }
            // The test an arm runs, `None` for any object, and what each
            // of its values passes.
            let test = |i: usize| -> Option<(Option<Vec<Alt>>, Option<Vec<Alt>>)> {
                let a = &flat.arms[i];
                let cx = a.context();
                if a.is_fallback() {
                    return None;
                }
                if let Some(preds) = a.arm.meta.attrs.js.instance() {
                    let alts = instance::alts(symbols, preds, &cx)?;
                    return Some((Some(alts.clone()), Some(alts)));
                }
                let [t] = a.arm.payload.as_slice() else {
                    return None;
                };
                let Type::Named(r) = symbols.head(t, &cx) else {
                    return None;
                };
                let Some((_, TypeDecl::Class(_))) = symbols.resolve_decl(&r.path, &cx) else {
                    return None;
                };
                let alts = instance::of_arm(symbols, &r.path, &cx);
                Some((alts, instance::held(symbols, &r.path, &cx)))
            };
            let same = union::indistinct(symbols, &flat);
            let shadowed = union::shadowed(symbols, &flat);
            for (k, &y) in flat.discrimination.iter().enumerate() {
                let Some((_, Some(held))) = test(y) else {
                    continue;
                };
                arms += 1;
                for &x in &flat.discrimination[..k] {
                    let takes = match test(x) {
                        Some((Some(by), _)) => instance::implies(symbols, &held, &by),
                        Some((None, _)) => true,
                        None => false,
                    };
                    let (first, later) = (&flat.arms[x].arm.name, &flat.arms[y].arm.name);
                    let warned = same
                        .iter()
                        .any(|(_, set)| set.contains(&x) && set.contains(&y))
                        || shadowed.iter().any(|(arm, ..)| *arm == y)
                        || src.contains(&format!(
                            "`{enum_name}`: arm `{first}` is tested before `{later}`"
                        ));
                    if takes && !warned {
                        silent.push(format!(
                            "{name}.tw: `{enum_name}` lists `{later}` after `{first}`"
                        ));
                    }
                }
            }
        }
    }
    assert!(arms > 100, "{arms} arms compared");
    assert_eq!(silent, [] as [&str; 0]);
}
