//! Producer tests: `.d.ts` → IR.
//!
//! Every `.d.ts` in `tests/lower/` is lowered and compared against the
//! IR snapshot beside it (`<name>.tw`), headed by the lowering diagnostics
//! as `//` comments. Every produced IR, including one per fixture of the
//! Rust snapshot suite, must print, read back equal, and pass strict
//! validation.
//!
//! Fixtures take `//! @ts-gen` directives: `--lib-name`, `--input`,
//! `--annotate`, `--attr`, `--provides`, `--no-cancel`, `--strict-nullable`,
//! `--bound` and `--with`. To update snapshots after intentional changes:
//!
//! ```sh
//! BLESS=1 cargo test --test lower
//! ```

use std::path::{Path, PathBuf};

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).to_path_buf()
}

#[derive(Default)]
struct Directives {
    lib_name: Option<String>,
    inputs: Vec<PathBuf>,
    annotate: Vec<PathBuf>,
    attrs: Vec<ts_gen::parse::attr::Attr>,
    provides: Vec<String>,
    opts: ts_gen::lower::Options,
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
                "--attr" => d.attrs.extend(
                    args.next()
                        .map(|s| ts_gen::parse::attr::parse(s).unwrap())
                        .into_iter()
                        .flatten(),
                ),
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
                _ => {}
            }
        }
    }
    d
}

/// The IR text of `fixture`, headed by its diagnostics, or what's wrong
/// with it.
fn produce(fixture: &Path) -> Result<String, String> {
    let mut d = directives(fixture);
    let mut files = vec![fixture.to_path_buf()];
    files.extend(d.inputs);
    let (module, mut gctx) =
        ts_gen::parse(&files, d.lib_name.as_deref()).map_err(|e| e.to_string())?;
    if !d.annotate.is_empty() {
        let (side, sgctx) =
            ts_gen::parse(&d.annotate, d.lib_name.as_deref()).map_err(|e| e.to_string())?;
        let errors = ts_gen::parse::annotate::apply(&mut gctx, &module, &side, &sgctx);
        if !errors.is_empty() {
            return Err(errors.join("\n"));
        }
    }
    let errors = ts_gen::parse::attr::apply(&mut gctx, &module, &d.attrs, d.lib_name.as_deref());
    if !errors.is_empty() {
        return Err(errors.join("\n"));
    }
    d.opts
        .once
        .extend(ts_gen::parse::attr::once_paths(&d.attrs));
    for spec in &d.provides {
        let p = ts_gen::provides::resolve(spec, &module, &mut gctx).map_err(|e| e.to_string())?;
        d.opts.provides.fns.extend(p.fns);
        d.opts.provides.classes.extend(p.classes);
    }
    let lowered = ts_gen::lower::lower_with(&module, &gctx, &d.opts);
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
    for diag in &lowered.diagnostics {
        out.push_str(&format!("// {diag}\n"));
    }
    out.push_str(&text);
    Ok(out)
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

fn dts_files(dir: &Path) -> Vec<PathBuf> {
    let mut files: Vec<PathBuf> = std::fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.to_string_lossy().ends_with(".d.ts"))
        .collect();
    files.sort();
    files
}

#[test]
fn snapshots() {
    let bless = std::env::var_os("BLESS").is_some();
    let mut failures = Vec::new();
    for fixture in dts_files(&root().join("tests/lower")) {
        let name = fixture
            .file_name()
            .unwrap()
            .to_string_lossy()
            .replace(".d.ts", "");
        let snapshot = fixture.with_file_name(format!("{name}.tw"));
        let actual = match produce(&fixture) {
            Ok(text) => text,
            Err(e) => {
                failures.push(format!("{name}: {e}"));
                continue;
            }
        };
        if bless {
            std::fs::write(&snapshot, &actual).unwrap();
            continue;
        }
        let expected = std::fs::read_to_string(&snapshot).unwrap_or_default();
        if expected != actual {
            let diff = similar::TextDiff::from_lines(&expected, &actual);
            failures.push(format!(
                "{name}: snapshot differs (BLESS=1 to update)\n{}",
                diff.unified_diff().context_radius(2)
            ));
        }
    }
    assert!(failures.is_empty(), "\n{}", failures.join("\n\n"));
}

/// Every Rust snapshot fixture lowers to a valid IR.
#[test]
fn every_fixture_lowers() {
    let mut failures = Vec::new();
    for fixture in dts_files(&root().join("tests/fixtures")) {
        if let Err(e) = produce(&fixture) {
            let name = fixture.file_name().unwrap().to_string_lossy().to_string();
            let head: Vec<&str> = e.lines().take(12).collect();
            failures.push(format!("{name}: {}", head.join("\n")));
        }
    }
    assert!(failures.is_empty(), "\n{}", failures.join("\n\n"));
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
