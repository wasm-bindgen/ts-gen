//! Reading `.d.ts` inputs: what every front end does before it lowers.

use std::path::PathBuf;

use anyhow::{bail, Result};
use ts_gen_abi::ir as abi;
use ts_gen_abi::surface::{surface, Root};
use walkdir::WalkDir;

use crate::context::GlobalContext;
use crate::ir::Module;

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
    /// Side `.d.ts` files or directories whose `@tw-abi`, `@throws` and
    /// `@tw-feature` tags are layered onto the inputs' declarations.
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
    let held = surface(ir, &libs.iter().collect::<Vec<_>>(), &roots);
    for (_, paths) in &mut files {
        paths.retain(|path| !held.missing().contains(&Root::Decl(path.clone())));
    }
    files
}
