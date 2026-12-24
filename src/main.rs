mod generator;

use std::ffi::OsString;
use std::path::{Path, PathBuf};

use anyhow::{anyhow, bail, Context, Result};
use clap::{ArgGroup, Parser};
use ts_gen::input;
use ts_gen_abi::ir::Ir;
use ts_gen_abi::profile::Profile;

/// Generate language bindings from TypeScript .d.ts files.
///
/// The input is `.d.ts` files or the IR they lower to (`.tw`). By default
/// the bindings come from a language generator (`--lang`), run on the IR;
/// `--ir`, `--json` and `--bridge` emit the IR, its lowered JSON, or the JS
/// bridge of a compiled language module instead. Arguments after `--` go
/// to the language generator.
#[derive(Parser, Debug)]
#[command(name = "ts-gen", version, about)]
#[command(group(ArgGroup::new("emit").multiple(false)))]
struct Cli {
    /// `.d.ts` files or directories, or one `.tw` IR file.
    #[arg(short, long, required = true, num_args = 1..)]
    input: Vec<PathBuf>,

    /// Where the output goes: the language generator's output, the file
    /// `--ir` or `--json` writes (stdout when omitted or `-`), or the
    /// directory `--bridge` writes into.
    #[arg(short, long)]
    output: Option<PathBuf>,

    /// The language to generate bindings for, `wasm-bindgen` by default,
    /// by running `ts-gen-<LANG>`.
    ///
    /// The generator is the binary `TS_GEN_<LANG>` names
    /// (`TS_GEN_WASM_BINDGEN`), or else one installed on first use, at
    /// this version, into ts-gen's cache directory. It is run as
    /// `ts-gen-<LANG> --input <ir.tw> --with <lib.tw>... [--lib-name
    /// <name>] [--output <out>]` and the arguments after `--`: the IR of
    /// the input, the lib IRs it resolves against, and the options given
    /// here that the IR doesn't state. Among its arguments, an `--export`
    /// value naming an input file is passed as the globals the file
    /// declares (`.Request`).
    #[arg(long, value_name = "LANG", group = "emit")]
    lang: Option<String>,

    /// Emit the ts-gen IR (`IR.md`). A `.tw` input is validated and
    /// printed again.
    #[arg(long, group = "emit")]
    ir: bool,

    /// Emit the IR lowered to JSON under `--profile`, for a language
    /// generator to read.
    #[arg(long, group = "emit")]
    json: bool,

    /// Emit the bridge of this compiled language module (`.wasm` or
    /// `.wat`) under `--profile`: `bridge.js` and `bridge.wasm`, written
    /// into the `--output` directory.
    #[arg(long, value_name = "MODULE", group = "emit")]
    bridge: Option<PathBuf>,

    /// The profile of `--json` and `--bridge`: a file holding the profile
    /// text, or the text itself (`all-host, results = single`). The
    /// default is `all-linear`.
    #[arg(long, value_name = "PROFILE")]
    profile: Option<String>,

    /// Also write `bridge.wat` (with `--bridge`).
    #[arg(long)]
    wat: bool,

    /// Shape `bridge.js` as a factory of bridges, one per instance of the
    /// language module (with `--bridge`).
    #[arg(long)]
    factory: bool,

    /// The lib IRs (`lib name;`) the IR's `with` names. With `.d.ts`
    /// input, the input's lib types resolve against them instead of
    /// being stubbed. A language generator's input resolves against the
    /// JS standard library, ts-gen's own `std`, when none is given.
    #[arg(long = "with", num_args = 1..)]
    with: Vec<PathBuf>,

    /// JS module specifier (required when .d.ts has top-level exports).
    #[arg(long)]
    lib_name: Option<String>,

    /// Side `.d.ts` files whose `@tw-abi`, `@throws`, `@tw-feature` and
    /// `@tw-struct` JSDoc tags are layered onto the input declarations,
    /// matched by declaration and member name.
    ///
    /// Upstream declaration files carry no such tags and editing a
    /// vendored copy does not survive an upgrade. A side file re-declares
    /// only the members it annotates (`interface Response { /** @tw-abi u16
    /// */ readonly status: number; }`), or a declaration alone for its
    /// feature (`/** @tw-feature d1 */ interface D1Database {}`) or to
    /// make it a struct (`/** @tw-struct */ interface Point {}`); the tags
    /// are applied to the input's declarations and the side file itself is
    /// not emitted. A name that matches nothing is an error.
    #[arg(long = "annotate", num_args = 1..)]
    annotate: Vec<PathBuf>,

    /// Keep `T | null | undefined` three-state in the IR, as `T?!`.
    ///
    /// By default it's `T?`, which writes `undefined`, a value TS accepts
    /// there. `T | null` is `T!` either way, since TS rejects
    /// `undefined` for it. Every target reads the IR this produces.
    #[arg(long = "strict-nullable")]
    strict_nullable: bool,

    /// What the module provides to JS, lowered as IR exports: a `.d.ts`
    /// whose exports are the module's, or `Name[.member,...]`, an input
    /// interface the default export implements.
    #[arg(long)]
    provides: Option<String>,

    /// Annotations at JS paths, as an `--annotate` side file states them:
    /// `path=attr` pairs, comma-separated (`Thenable.then.onfulfilled=once,
    /// Response.status=abi(u16)`). A path is `Owner.member`,
    /// `Owner.member.param`, `function` or `function.param`; an attribute
    /// is `once`, `readonly`, `abi(<scalar>)`, `throws(<types>)`,
    /// `slice(<mode>)`, `retype(<type>)` or `feature(<names>)`, which a
    /// declaration's name alone takes too (`D1Database=feature(d1, sql)`),
    /// as a dictionary's takes `struct` (`Point=struct`).
    #[arg(long = "attr", num_args = 1..)]
    attr: Vec<String>,

    /// Don't make future-returning calls cancellable through an
    /// `AbortSignal` dictionary field.
    #[arg(long = "no-cancel")]
    no_cancel: bool,

    /// A concrete bound, `Decl.Param=T,U` in IR types (`Map.K=Str,f64`).
    #[arg(long = "bound", num_args = 1..)]
    bound: Vec<String>,

    /// Produce the lib IR `name` of the `--root` declarations.
    #[arg(long = "emit-lib", value_name = "NAME", requires = "root")]
    emit_lib: Option<String>,

    /// A declaration a value is one of, whatever reaches it (IR.md §4):
    /// it is no `type interface`. With `--emit-lib`, a root declaration
    /// of the lib, by global name.
    #[arg(long = "root", num_args = 1.., value_delimiter = ',')]
    root: Vec<String>,

    /// State no `type interface` (IR.md §4): every interface of the
    /// input is one a value may be, as under `--root` for each.
    ///
    /// By default an interface the declarations name only as a map, the
    /// operand of a `keyof` or the object of an index, is stated a `type
    /// interface`, which binds no constructor, property or conversion. A
    /// lib's are the lib's to state (`--with`) and stay, with what of the
    /// input extends one.
    #[arg(long = "no-type-interfaces")]
    no_type_interfaces: bool,

    /// Arguments for the language generator.
    #[arg(last = true, value_name = "GENERATOR ARGS")]
    generator_args: Vec<OsString>,
}

impl Cli {
    /// The first option given that only `.d.ts` input takes.
    fn dts_only(&self) -> Option<&'static str> {
        [
            ("--lib-name", self.lib_name.is_some()),
            ("--annotate", !self.annotate.is_empty()),
            ("--strict-nullable", self.strict_nullable),
            ("--provides", self.provides.is_some()),
            ("--attr", !self.attr.is_empty()),
            ("--no-cancel", self.no_cancel),
            ("--bound", !self.bound.is_empty()),
            ("--emit-lib", self.emit_lib.is_some()),
            ("--root", !self.root.is_empty()),
            ("--no-type-interfaces", self.no_type_interfaces),
        ]
        .into_iter()
        .find_map(|(flag, given)| given.then_some(flag))
    }
}

fn main() -> Result<()> {
    let cli = Cli::parse();
    if cli.bridge.is_none() {
        if let Some(flag) = [("--wat", cli.wat), ("--factory", cli.factory)]
            .into_iter()
            .find_map(|(flag, given)| given.then_some(flag))
        {
            bail!("{flag} applies to --bridge");
        }
        if cli.profile.is_some() && !cli.json {
            bail!("--profile applies to --json and --bridge");
        }
    }
    if !(cli.ir || cli.json || cli.bridge.is_some()) {
        std::process::exit(generate(&cli)?);
    }
    if !cli.generator_args.is_empty() {
        bail!("the arguments after `--` are a language generator's, and none runs here");
    }
    let libs = read_libs(&cli.with)?;
    let ir = read_ir(&cli, &libs)?.ir;
    if cli.ir {
        return write_text(cli.output.as_deref(), &ts_gen_abi::text::print(&ir));
    }
    let profile = match &cli.profile {
        Some(v) => {
            let src = std::fs::read_to_string(v).unwrap_or_else(|_| v.clone());
            Profile::parse(&src).map_err(|e| anyhow!("--profile {v}: {e}"))?
        }
        None => Profile::default(),
    };
    let Some(module) = &cli.bridge else {
        let named = ts_gen_abi::resolve::libs_for(&ir, &libs).unwrap_or_default();
        let json = ts_gen_abi::json::lower_with(&ir, &named, &profile).pretty();
        return write_text(cli.output.as_deref(), &json);
    };
    let Some(dir) = &cli.output else {
        bail!("--bridge writes into a directory: pass --output <dir>");
    };
    let language = match module.extension().is_some_and(|e| e == "wat") {
        true => wat::parse_file(module).map_err(|e| anyhow!("{e}"))?,
        false => {
            std::fs::read(module).with_context(|| format!("Failed to read {}", module.display()))?
        }
    };
    let opts = ts_gen_bridge::Options {
        factory: cli.factory,
    };
    let bridge = ts_gen_bridge::generate_opts(&ir, &libs, &profile, &language, opts)
        .map_err(|e| anyhow!("{e}"))?;
    for w in &bridge.warnings {
        eprintln!("[ts-gen] bridge: {w}");
    }
    std::fs::create_dir_all(dir)
        .with_context(|| format!("Failed to create directory: {}", dir.display()))?;
    let write = |name: &str, bytes: &[u8]| {
        let path = dir.join(name);
        std::fs::write(&path, bytes).with_context(|| format!("Failed to write {}", path.display()))
    };
    write("bridge.js", bridge.js.as_bytes())?;
    write("bridge.wasm", &bridge.wasm)?;
    if cli.wat {
        write("bridge.wat", bridge.wat.as_bytes())?;
    }
    eprintln!("[ts-gen] Wrote {}", dir.display());
    Ok(())
}

/// Runs the language generator on the input's IR and returns its exit
/// code.
fn generate(cli: &Cli) -> Result<i32> {
    let lang = cli.lang.as_deref().unwrap_or("wasm-bindgen");
    generator::check_lang(lang)?;
    let scratch = Scratch::default();
    let mut with = cli.with.clone();
    if with.is_empty() {
        with.push(scratch.write("std.tw", ts_gen_abi::STD_IR)?);
    }
    let libs = read_libs(&with)?;
    let input = read_ir(cli, &libs)?;
    let ir = match &cli.input[..] {
        [path] if is_tw(path) => path.clone(),
        _ => scratch.write("input.tw", &ts_gen_abi::text::print(&input.ir))?,
    };
    let mut args: Vec<OsString> = vec!["--input".into(), ir.into()];
    for lib in with {
        args.extend(["--with".into(), lib.into()]);
    }
    if let Some(name) = &cli.lib_name {
        args.extend(["--lib-name".into(), name.into()]);
    }
    if let Some(output) = &cli.output {
        args.extend(["--output".into(), output.into()]);
    }
    args.extend(input.export_globals(&cli.generator_args, &libs)?);
    generator::run(lang, &args)
}

/// The files handed to a language generator, in a directory of this
/// process's, removed with it.
#[derive(Default)]
struct Scratch(std::cell::OnceCell<PathBuf>);

impl Scratch {
    fn write(&self, name: &str, text: &str) -> Result<PathBuf> {
        if self.0.get().is_none() {
            let since = std::time::UNIX_EPOCH.elapsed().unwrap_or_default();
            let name = format!("ts-gen-{}-{}", std::process::id(), since.as_nanos());
            let dir = std::env::temp_dir().join(name);
            // Not `create_dir_all`: a directory already there is another's.
            std::fs::create_dir(&dir)
                .with_context(|| format!("Failed to create directory: {}", dir.display()))?;
            let _ = self.0.set(dir);
        }
        let path = self.0.get().expect("created").join(name);
        std::fs::write(&path, text)
            .with_context(|| format!("Failed to write {}", path.display()))?;
        Ok(path)
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        if let Some(dir) = self.0.get() {
            let _ = std::fs::remove_dir_all(dir);
        }
    }
}

/// The input's IR, validated.
struct Input {
    ir: Ir,
    /// The parse of `.d.ts` input.
    parse: Option<(ts_gen::ir::Module, ts_gen::context::GlobalContext)>,
}

impl Input {
    /// A generator's arguments, each `--export` value that names an input
    /// file replaced by the globals the file declares
    /// ([`input::file_globals`]).
    fn export_globals(&self, args: &[OsString], libs: &[Ir]) -> Result<Vec<OsString>> {
        // `--export=a.d.ts` and `-Ea.d.ts` are `--export a.d.ts`: a file is
        // several values.
        let split = |arg: &OsString| {
            let arg_str = arg.to_str();
            let joined = arg_str
                .and_then(|a| a.split_once('='))
                .filter(|(flag, _)| ["--export", "-E"].contains(flag));
            let attached = || {
                let value = arg_str?.strip_prefix("-E")?;
                (!value.is_empty()).then_some(("-E", value))
            };
            match joined.or_else(attached) {
                Some((flag, value)) => vec![flag.into(), value.into()],
                None => vec![arg.clone()],
            }
        };
        let args: Vec<OsString> = args.iter().flat_map(split).collect();
        let mut globals = None;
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
            while let Some(value) = args.next_if(|a| !a.to_string_lossy().starts_with('-')) {
                if !Path::new(value).exists() {
                    values.push(value.clone());
                    continue;
                }
                // An IR has no record of the files it was lowered from.
                let Some((module, gctx)) = &self.parse else {
                    let file = value.to_string_lossy();
                    bail!("--export: `{file}` is a file, and the input is an IR: name its declarations");
                };
                let globals = globals
                    .get_or_insert_with(|| input::file_globals(module, gctx, &self.ir, libs));
                let mut input = false;
                for file in input::resolve_input_files(&[value.into()])? {
                    let file = file.canonicalize().unwrap_or(file);
                    let globals = globals.iter().filter(|(path, _)| *path == file);
                    let paths = globals.flat_map(|(_, paths)| {
                        input = true;
                        paths
                    });
                    values.extend(paths.map(|p| ts_gen_abi::text::print_path(p).into()));
                }
                // A declaration that has the name of a file of the working
                // directory would be exported as nothing.
                if !input {
                    let file = value.to_string_lossy();
                    bail!("--export: `{file}` is a file that is no input: a declaration of that name is `.{file}`");
                }
            }
            if !values.is_empty() {
                kept = true;
                out.push(arg.clone());
                out.extend(values);
            }
        }
        if given && !kept {
            bail!("--export: the files named declare no global");
        }
        Ok(out)
    }
}

fn read_libs(paths: &[PathBuf]) -> Result<Vec<Ir>> {
    let mut libs = Vec::new();
    for path in paths {
        let src = std::fs::read_to_string(path)
            .with_context(|| format!("Failed to read --with {}", path.display()))?;
        let lib =
            ts_gen_abi::text::parse(&src).map_err(|e| anyhow!("--with {}: {e}", path.display()))?;
        if lib.lib.is_none() {
            bail!("--with {}: not a lib IR (no `lib name;`)", path.display());
        }
        libs.push(lib);
    }
    // A lib is an IR as the input is. One read alone may name a lib that
    // isn't given, so a name it doesn't declare is no error here.
    for (path, lib) in paths.iter().zip(&libs) {
        let checks = ts_gen_abi::validate::Options {
            libs: &libs,
            allow_unresolved: true,
        };
        if let Err(errors) = ts_gen_abi::validate::validate_with(lib, checks) {
            for e in &errors {
                eprintln!("[ts-gen] --with {}: {e}", path.display());
            }
            bail!("--with {}: the lib IR doesn't validate", path.display());
        }
    }
    Ok(libs)
}

fn is_tw(path: &Path) -> bool {
    path.extension().is_some_and(|e| e == "tw") && !path.is_dir()
}

/// The input: a `.tw` file's IR, or the `.d.ts` files' lowering.
fn read_ir(cli: &Cli, libs: &[Ir]) -> Result<Input> {
    let input = match &cli.input[..] {
        [path] if is_tw(path) => {
            if let Some(flag) = cli.dts_only() {
                bail!("{flag} applies to .d.ts input, and the input is an IR");
            }
            let src = std::fs::read_to_string(path)
                .with_context(|| format!("Failed to read {}", path.display()))?;
            let ir =
                ts_gen_abi::text::parse(&src).map_err(|e| anyhow!("{}: {e}", path.display()))?;
            Input { ir, parse: None }
        }
        inputs if inputs.iter().any(|p| is_tw(p)) => {
            bail!("a .tw input is the only input: it can't be combined with others")
        }
        inputs => lower(cli, inputs, libs)?,
    };
    let checks = ts_gen_abi::validate::Options {
        libs,
        ..Default::default()
    };
    if let Err(errors) = ts_gen_abi::validate::validate_with(&input.ir, checks) {
        for e in &errors {
            eprintln!("[ts-gen] ir: {e}");
        }
        bail!("the IR doesn't validate");
    }
    Ok(input)
}

fn lower(cli: &Cli, inputs: &[PathBuf], libs: &[Ir]) -> Result<Input> {
    let files = input::resolve_input_files(inputs)?;
    if files.is_empty() {
        bail!("No .d.ts files found in the specified input paths");
    }
    eprintln!("[ts-gen] Processing {} file(s)...", files.len());
    let attrs = ts_gen::parse::attr::parse_all(&cli.attr).map_err(|e| anyhow!("--attr {e}"))?;
    let load = input::Load {
        lib_name: cli.lib_name.as_deref(),
        annotate: &cli.annotate,
        attrs: &attrs,
    };
    let (module, mut gctx) = input::load(&files, &load)?;
    let mut opts = ts_gen::lower::Options {
        once: ts_gen::parse::attr::once_paths(&attrs),
        cancel: !cli.no_cancel,
        strict_nullable: cli.strict_nullable,
        type_interfaces: !cli.no_type_interfaces,
        with: libs.to_vec(),
        ..Default::default()
    };
    for b in &cli.bound {
        opts.bounds
            .push(ts_gen::lower::parse_bound(b).map_err(|e| anyhow!("--bound {e}"))?);
    }
    if let Some(spec) = &cli.provides {
        // The inputs' diagnostics are printed by now: what the provides
        // file is read without is found here.
        let printed = gctx.diagnostics.diagnostics.len();
        let provides = ts_gen::provides::resolve(spec, &module, &mut gctx);
        gctx.diagnostics.emit_since(printed);
        opts.provides = provides?;
    }
    match &cli.emit_lib {
        Some(name) => {
            opts.lib = Some(ts_gen::lower::LibOptions {
                name: name.clone(),
                roots: cli.root.clone(),
            })
        }
        None => opts.roots = cli.root.clone(),
    }
    // A declaration a generator is told to export by name is one too.
    opts.roots
        .extend(input::exported_names(&cli.generator_args));
    let lowered = ts_gen::lower::lower_with(&module, &gctx, &opts);
    if cli.emit_lib.is_none() {
        for root in &cli.root {
            if !ts_gen::lower::names_declaration(&lowered.ir, libs, root) {
                bail!("--root: `{root}` names no class, interface, enum or alias of the input");
            }
        }
    }
    for d in &lowered.diagnostics {
        eprintln!("[ts-gen] ir: {d}");
    }
    input::report_errors(&lowered, &mut gctx, &load)?;
    Ok(Input {
        ir: lowered.ir,
        parse: Some((module, gctx)),
    })
}

/// Writes `text` to `path`, or to stdout for no path or `-`.
fn write_text(path: Option<&Path>, text: &str) -> Result<()> {
    match path.filter(|p| p.as_os_str() != "-") {
        None => print!("{text}"),
        Some(path) => {
            if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
                std::fs::create_dir_all(parent)
                    .with_context(|| format!("Failed to create directory: {}", parent.display()))?;
            }
            std::fs::write(path, text)
                .with_context(|| format!("Failed to write {}", path.display()))?;
            eprintln!("[ts-gen] Wrote {}", path.display());
        }
    }
    Ok(())
}
