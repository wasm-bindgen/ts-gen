//! What the producer's tests share: a fixture's parse, under its `//!
//! @ts-gen` directives, and the text of the IR it lowers to.

use std::path::{Path, PathBuf};

pub fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).to_path_buf()
}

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
                "--root" => d.opts.roots.extend(args.next().map(Into::into)),
                "--no-type-interfaces" => d.opts.type_interfaces = false,
                other => d.generator.push(other.into()),
            }
        }
    }
    // A declaration the generator is told to export by name is a root.
    let exported = ts_gen::input::exported_names(&d.generator);
    d.opts.roots.extend(exported);
    d
}

/// A fixture as its inputs parse, before it is lowered.
pub struct Parsed {
    pub module: ts_gen::ir::Module,
    pub gctx: ts_gen::context::GlobalContext,
    directives: Directives,
    attrs: Vec<ts_gen::parse::attr::Attr>,
}

pub fn parse(fixture: &Path, strict: bool) -> Result<Parsed, String> {
    let mut d = directives(fixture);
    d.opts.strict_nullable |= strict;
    let mut files = vec![fixture.to_path_buf()];
    files.extend(d.inputs.iter().cloned());
    let attrs = ts_gen::parse::attr::parse_all(&d.attrs)?;
    let load = ts_gen::input::Load {
        lib_name: d.lib_name.as_deref(),
        annotate: &d.annotate,
        attrs: &attrs,
    };
    let (module, gctx) = ts_gen::input::load(&files, &load).map_err(|e| e.to_string())?;
    Ok(Parsed {
        module,
        gctx,
        directives: d,
        attrs,
    })
}

impl Parsed {
    /// The fixture as `--no-type-interfaces` lowers it.
    #[allow(dead_code)]
    pub fn without_type_interfaces(mut self) -> Parsed {
        self.directives.opts.type_interfaces = false;
        self
    }

    /// The IR text, headed by its diagnostics, or what's wrong with it:
    /// lowered as `ts-gen --lang wasm-bindgen` lowers it, for the
    /// `generator` it then runs, or as `ts-gen --ir` does. `edit` is given
    /// the IR before it is printed.
    pub fn lower(
        self,
        generator: bool,
        edit: impl FnOnce(&mut ts_gen_abi::ir::Ir) -> Result<(), String>,
    ) -> Result<String, String> {
        let Parsed {
            module,
            mut gctx,
            directives: mut d,
            attrs,
        } = self;
        if generator {
            d.opts
                .with
                .push(ts_gen_abi::text::parse(ts_gen_abi::STD_IR).unwrap());
        } else if !d.generator.is_empty() {
            return Err(format!("`{}` is no option of `--ir`", d.generator[0]));
        }
        d.opts.once.extend(ts_gen::parse::attr::once_paths(&attrs));
        for spec in &d.provides {
            let p =
                ts_gen::provides::resolve(spec, &module, &mut gctx).map_err(|e| e.to_string())?;
            d.opts.provides.fns.extend(p.fns);
            d.opts.provides.classes.extend(p.classes);
        }
        let mut lowered = ts_gen::lower::lower_with(&module, &gctx, &d.opts);
        let load = ts_gen::input::Load {
            lib_name: d.lib_name.as_deref(),
            annotate: &d.annotate,
            attrs: &attrs,
        };
        ts_gen::input::report_errors(&lowered, &mut gctx, &load).map_err(|e| e.to_string())?;
        edit(&mut lowered.ir)?;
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
        if generator {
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
