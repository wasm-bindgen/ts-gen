//! Reading `.d.ts` inputs: what every front end does before it lowers.

use std::path::PathBuf;

use anyhow::{bail, Result};
use ts_gen_abi::ir as abi;
use ts_gen_abi::resolve::{Context, Symbols, TypeDecl};
use ts_gen_abi::surface::{surface, Root};
use walkdir::WalkDir;

use crate::context::GlobalContext;
use crate::ir::Module;

/// The declarations a generator's arguments `--export` by name: each
/// value of `--export` or `-E` that is no file, a file standing for the
/// globals it declares. One that names a module names no declaration.
pub fn exported_names<S: AsRef<std::ffi::OsStr>>(args: &[S]) -> Vec<String> {
    let mut out = Vec::new();
    let mut exporting = false;
    for arg in args {
        let arg = arg.as_ref().to_string_lossy();
        // A value attached to the flag is the first of its values.
        let attached = arg.strip_prefix("--export=");
        let attached = attached.or_else(|| Some(arg.strip_prefix("-E")?.trim_start_matches('=')));
        let value = match attached {
            Some(value) => {
                exporting = true;
                value
            }
            None if arg == "--export" => {
                exporting = true;
                continue;
            }
            None if arg.starts_with('-') => {
                exporting = false;
                continue;
            }
            None if exporting => &arg[..],
            None => continue,
        };
        if value.is_empty() {
            continue;
        }
        if !std::path::Path::new(value).exists() {
            out.push(value.to_string());
        }
    }
    out
}

/// The `.d.ts` files `paths` name: each file as given, and every `.d.ts`
/// under each directory.
pub fn resolve_input_files(paths: &[PathBuf]) -> Result<Vec<PathBuf>> {
    let mut files = Vec::new();
    for path in paths {
        if path.is_dir() {
            for entry in WalkDir::new(path) {
                let entry = entry?;
                if entry.file_type().is_file()
                    && entry.file_name().to_string_lossy().ends_with(".d.ts")
                {
                    files.push(entry.into_path());
                }
            }
        } else if path.is_file() {
            files.push(path.clone());
        } else {
            bail!("Input path does not exist: {}", path.display());
        }
    }
    Ok(files)
}

/// How [`load`] reads its inputs.
pub struct Load<'a> {
    /// The JS module specifier of an input with top-level exports.
    pub lib_name: Option<&'a str>,
    /// Side `.d.ts` files or directories whose `@tw-abi`, `@throws`,
    /// `@tw-feature` and `@tw-struct` tags are layered onto the inputs'
    /// declarations.
    pub annotate: &'a [PathBuf],
    /// `--attr` annotations, applied after the side files; `once` is the
    /// lowering's.
    pub attrs: &'a [crate::parse::attr::Attr],
}

/// Parses the inputs and applies `--annotate`, printing the diagnostics.
pub fn load(files: &[PathBuf], opts: &Load) -> Result<(Module, GlobalContext)> {
    let (module, mut gctx) = crate::parse(files, opts.lib_name)?;

    // A diagnostic the inputs and the side files both report prints once.
    let mut seen = Default::default();
    if !opts.annotate.is_empty() {
        let files = resolve_input_files(opts.annotate)?;
        let (annotations, agctx) = crate::parse(&files, opts.lib_name)?;
        agctx.diagnostics.emit_unseen(&mut seen);
        if agctx.diagnostics.has_errors() {
            let files: Vec<String> = opts
                .annotate
                .iter()
                .map(|p| p.display().to_string())
                .collect();
            bail!("--annotate: invalid tags in {}", files.join(", "));
        }
        let errors = crate::parse::annotate::apply(&mut gctx, &module, &annotations, &agctx);
        if !errors.is_empty() {
            bail!("--annotate:\n  {}", errors.join("\n  "));
        }
    }
    let errors = crate::parse::attr::apply(&mut gctx, &module, opts.attrs, opts.lib_name);
    if !errors.is_empty() {
        bail!("--attr:\n  {}", errors.join("\n  "));
    }

    gctx.diagnostics.emit_unseen(&mut seen);
    Ok((module, gctx))
}

/// Reports the errors lowering found, with the IR still produced: a
/// constant declared again with another value, and each `@tw-abi` tag on
/// a numeric literal that is no constant. A tag is an error of where it
/// is written: one of the input's JSDoc is a diagnostic, as the parse's
/// are, and one `--annotate` or `--attr` laid over the input fails the
/// run, as theirs do.
pub fn report_errors(
    lowered: &crate::lower::Lowered,
    gctx: &mut GlobalContext,
    opts: &Load,
) -> Result<()> {
    let (overlaid, written): (Vec<_>, Vec<_>) = lowered.stray_tags.iter().partition(|t| t.overlaid);
    let mut found = crate::util::diagnostics::DiagnosticCollector::new();
    let written = written.iter().map(|t| &t.message);
    for message in lowered.redeclared.iter().chain(written) {
        gctx.diagnostics.error(message);
        found.error(message);
    }
    found.emit();
    if !overlaid.is_empty() {
        let flag = match (opts.annotate.is_empty(), opts.attrs.is_empty()) {
            (false, true) => "--annotate",
            (true, false) => "--attr",
            _ => "--annotate, --attr",
        };
        let messages: Vec<&str> = overlaid.iter().map(|t| t.message.as_str()).collect();
        bail!("{flag}:\n  {}", messages.join("\n  "));
    }
    Ok(())
}

/// The globals each input file declares that `ir`, the lowering of
/// `module` against `libs`, holds: the canonical path of each file with
/// the rooted paths of its globals (`.Request`). The IR is one root, with
/// no record of the files, so a generator selects a file by these.
pub fn file_globals(
    module: &Module,
    gctx: &GlobalContext,
    ir: &abi::Ir,
    libs: &[abi::Ir],
) -> Vec<(PathBuf, Vec<abi::Path>)> {
    let rooted = |(public, _)| abi::Path::rooted([public]);
    let globals = |root: &crate::ir::Root| gctx.exports.entries(root.exports).map(rooted);
    let files = module.file_roots.iter();
    let mut files: Vec<_> = files
        .map(|(path, root)| (path.clone(), globals(root).collect::<Vec<_>>()))
        .collect();
    let roots = files.iter().flat_map(|(_, paths)| paths);
    let roots: Vec<Root> = roots.cloned().map(Root::Decl).collect();
    let libs: Vec<&abi::Ir> = libs.iter().collect();
    let held = surface(ir, &libs, &roots);
    // A `type interface` declares nothing by itself: it is what a `keyof`
    // or an index of another global names.
    let symbols = Symbols::with_libs(ir, &libs);
    let map = |path: &abi::Path| {
        let decl = symbols.resolve_decl(path, &Context::default());
        matches!(decl, Some((_, TypeDecl::Class(c))) if c.type_level)
    };
    for (_, paths) in &mut files {
        paths.retain(|path| !held.missing().contains(&Root::Decl(path.clone())) && !map(path));
    }
    files
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_export_names_a_declaration_where_it_is_no_file() {
        let here = concat!(env!("CARGO_MANIFEST_DIR"), "/Cargo.toml");
        let args = [
            "--mono",
            "--export",
            here,
            "Request",
            "ns.Map",
            "--errors-as-error",
            "x",
        ];
        assert_eq!(exported_names(&args), ["Request", "ns.Map"]);
        let args = [
            &format!("--export={here}"),
            "--export=A",
            "-EB",
            "-E=C",
            "-E",
            "D",
        ];
        assert_eq!(exported_names(&args), ["A", "B", "C", "D"]);
        // A value attached to its flag is the first of its values.
        let args = ["--export=A", "B", "--mono", "x", "-EC", "D"];
        assert_eq!(exported_names(&args), ["A", "B", "C", "D"]);
    }

    #[test]
    fn a_stray_tag_is_an_error_of_where_it_is_written() {
        let src = "declare class C { /** @tw-abi u8 */ static count: 3; readonly kind: 7; }";
        let (module, mut gctx) = crate::parse_source(src, None).unwrap();
        let none = Load {
            lib_name: None,
            annotate: &[],
            attrs: &[],
        };
        let message = |at: &str, literal: &str| {
            format!(
                "`@tw-abi u8` on `{at}`: `{literal}` cannot cross as `u8` (the tag states the \
                 scalar of a constant, and this literal is none)"
            )
        };

        // The input's JSDoc: reported, as the parse's errors are.
        let lowered = crate::lower::lower(&module, &gctx);
        assert!(!gctx.diagnostics.has_errors());
        report_errors(&lowered, &mut gctx, &none).unwrap();
        let errors: Vec<&str> = (gctx.diagnostics.diagnostics.iter())
            .filter(|d| d.level == crate::util::diagnostics::DiagnosticLevel::Error)
            .map(|d| d.message.as_str())
            .collect();
        assert_eq!(errors, [message("C.count", "3")]);

        // An `--attr`: the run fails, as on its other errors.
        let attrs = crate::parse::attr::parse_all(&["C.kind=abi(u8)".into()]).unwrap();
        let applied = crate::parse::attr::apply(&mut gctx, &module, &attrs, None);
        assert_eq!(applied, [""; 0]);
        let lowered = crate::lower::lower(&module, &gctx);
        let load = Load {
            attrs: &attrs,
            ..none
        };
        let failure = report_errors(&lowered, &mut gctx, &load).unwrap_err();
        assert_eq!(
            failure.to_string(),
            format!("--attr:\n  {}", message("C.kind", "7"))
        );
    }
}
