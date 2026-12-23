//! The `tw` bridge generator (IR.md §1, §19).
//!
//! It reads the IR, a profile and the compiled language module, and writes
//! the bridge: ESM JS glue for the JS ABI, plus a Wasm module that provides
//! the imports whose wire holds GC carriers. Every other import is a glue
//! function the language calls directly.
//!
//! The glue converts between JS values and linear forms only. The bridge
//! module translates GC carriers to and from linear forms in its own
//! scratch memory, so one set of conversions serves every profile
//! ([`form`]).

mod entry;
mod form;
mod js;
mod module;
mod plan;
mod runtime;
mod wat;

use std::fmt::{self, Write};

use ts_gen_abi::ir::Ir;
use ts_gen_abi::layout::Layouts;
use ts_gen_abi::profile::{MemoryWidth, Profile, Refs, Results, Stack, Throws};
use ts_gen_abi::protocol;

use form::Forms;
use js::{js_str, prop, Glue};
use plan::Plan;

#[derive(Debug)]
pub enum Error {
    Profile(String),
    Ir(String),
    Module(String),
    Import(String),
    Layout(ts_gen_abi::layout::Error),
    /// Valid, but not implemented by this bridge yet.
    Unsupported(String),
    Assemble(String),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Profile(m) => write!(f, "profile: {m}"),
            Error::Ir(m) => write!(f, "IR: {m}"),
            Error::Module(m) => write!(f, "language module: {m}"),
            Error::Import(m) => write!(f, "import {m}"),
            Error::Layout(e) => write!(f, "layout: {e}"),
            Error::Unsupported(m) => write!(f, "unsupported: {m}"),
            Error::Assemble(m) => write!(f, "bridge module: {m}"),
        }
    }
}

impl std::error::Error for Error {}

impl From<ts_gen_abi::layout::Error> for Error {
    fn from(e: ts_gen_abi::layout::Error) -> Error {
        Error::Layout(e)
    }
}

pub type Result<T> = std::result::Result<T, Error>;

/// Whether an entry's language may leave an error the bridge throws in
/// place of its results (§15): `("tw:err", "set:E")` under `throws = js`,
/// and that or `("tw:err", "set:")` from any entry under `throws = status`.
pub(crate) fn pending(p: &Profile, sig: &ts_gen_abi::layout::Signature) -> bool {
    match p.throws {
        Throws::Tag => false,
        Throws::Js => sig.throws.is_some(),
        Throws::Status => true,
    }
}

pub(crate) fn unsupported<T>(m: impl Into<String>) -> Result<T> {
    Err(Error::Unsupported(m.into()))
}

/// A generated bridge.
pub struct Bridge {
    /// The ESM glue. It exports `instantiate(language, bridge)`, taking both
    /// compiled modules and returning the language's instance, or with
    /// [`Options::factory`], `createBridge()`.
    pub js: String,
    /// The bridge module, as text and binary.
    pub wat: String,
    pub wasm: Vec<u8>,
    /// Approximations, by the import or export they're in.
    pub warnings: Vec<String>,
}

/// The shape of the generated JS.
#[derive(Clone, Copy, Debug, Default)]
pub struct Options {
    /// The ESM module holds one bridge, so it instantiates one language
    /// instance. With `factory` it exports `createBridge()` instead, which
    /// returns a new bridge each call: an object with `instantiate`,
    /// `scratchUse`, `tableLive` and the exports, over its own state. A host running
    /// several instances of the language (a pool) makes one per instance.
    /// An export can't take one of the bridge's own field names.
    pub factory: bool,
}

pub fn generate(ir: &Ir, profile: &Profile, language: &[u8]) -> Result<Bridge> {
    generate_with(ir, &[], profile, language)
}

/// [`generate`] for an IR resolving against the lib IRs its `with` names
/// (§5). A lib's declarations are JS values like the IR's own; only the
/// language's imports add glue.
pub fn generate_with(ir: &Ir, libs: &[Ir], profile: &Profile, language: &[u8]) -> Result<Bridge> {
    generate_opts(ir, libs, profile, language, Options::default())
}

/// [`generate_with`], shaped by `opts`.
pub fn generate_opts(
    ir: &Ir,
    libs: &[Ir],
    profile: &Profile,
    language: &[u8],
    opts: Options,
) -> Result<Bridge> {
    profile.check().map_err(Error::Profile)?;
    let vopts = ts_gen_abi::validate::Options {
        libs,
        ..Default::default()
    };
    ts_gen_abi::validate::validate_with(ir, vopts).map_err(|es| {
        Error::Ir(
            es.iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>()
                .join("\n"),
        )
    })?;
    let libs = ts_gen_abi::resolve::libs_for(ir, libs).map_err(|m| Error::Ir(m.join(", ")))?;
    let l = Layouts::with_libs(ir, &libs, profile);
    let f = Forms::new(profile);
    let m = module::Module::read(language, profile)?;
    let plan = Plan::new(&l, &m)?;
    let mut warnings = warnings(&l, &plan);
    // Whether the language receives table slots it owns (§11).
    let mut owned = false;

    let mut g = Glue::new(&l, &f, ir, libs);
    let keys = m.export_funcs.iter();
    g.lang_exports = keys.filter_map(|(n, _)| profile.export_of(n)).collect();
    g.sides(&plan);
    let mut w = wat::Wat::new(&l, &f);
    let mut funcs = Vec::new();
    let mut imports: Vec<(String, String, String)> = Vec::new();
    let mut glue_imports: Vec<String> = Vec::new();
    let index = profile.refs == Refs::Index;
    for (i, func) in plan.funcs.iter().enumerate() {
        if let plan::Op::RetPop(vt) | plan::Op::RetPush(vt) = &func.op {
            let op = if matches!(func.op, plan::Op::RetPush(_)) {
                "push"
            } else {
                "pop"
            };
            imports.push((
                func.module.clone(),
                func.name.clone(),
                format!("$B.{op}_{vt}"),
            ));
            continue;
        }
        if let plan::Op::Constant(c) = &func.op {
            if index {
                // The constants' static slots (§14).
                imports.push((
                    func.module.clone(),
                    func.name.clone(),
                    format!("$B.{c}_slot"),
                ));
                continue;
            }
            let name = w.constant(c);
            let value = match *c {
                protocol::TRUE => "true",
                protocol::FALSE => "false",
                _ => "undefined",
            };
            let glue = format!("{name}: {value}");
            if !glue_imports.contains(&glue) {
                glue_imports.push(glue);
            }
            imports.push((func.module.clone(), func.name.clone(), format!("$B.{name}")));
            continue;
        }
        // The bridge module's own, which under `refs = index` the language
        // reaches through slots (§13).
        let own = match &func.op {
            plan::Op::ErrTake => Some("kept_exn"),
            plan::Op::ErrRethrow => Some("rethrow"),
            _ => None,
        };
        if let Some(own) = own {
            let value = if index {
                let export = format!("ix{i}");
                w.index_import(&export, own, false, &func.core.ty);
                owned |= matches!(func.op, plan::Op::ErrTake);
                format!("$B.{export}")
            } else {
                format!("$B.{own}")
            };
            imports.push((func.module.clone(), func.name.clone(), value));
            continue;
        }
        // Under `throws = status` the status takes slot 0, and the inner
        // call's slot 0 spills ahead of its own spill.
        let (ty, spill) = match func.status {
            Some(_) => {
                let results: Vec<_> = func
                    .core
                    .ty
                    .results
                    .iter()
                    .chain(&func.core.spill)
                    .map(ts_gen_abi::layout::ValType::nullable)
                    .collect();
                let ty = |results| ts_gen_abi::layout::FuncType {
                    params: func.core.ty.params.clone(),
                    results,
                };
                if profile.results == Results::Single {
                    (ty(vec![ts_gen_abi::layout::ValType::I32]), results)
                } else {
                    let all = std::iter::once(ts_gen_abi::layout::ValType::I32)
                        .chain(results)
                        .collect();
                    (ty(all), Vec::new())
                }
            }
            None => (func.core.ty.clone(), func.core.spill.clone()),
        };
        spill_fits(&spill, index, &|| js_comment(&func.module, &func.name))?;
        let name = format!("$f{i}");
        let gc = func
            .sig
            .params
            .iter()
            .chain(&func.sig.results)
            .any(|p| f.has_gc(&p.repr));
        let rs: Vec<String> = func.core.ty.results.iter().map(|v| w.ty_name(v)).collect();
        let area = if gc {
            w.glue_area(func)?
        } else if profile.results == Results::Multi {
            w.ret_area(&rs)
        } else {
            None
        };
        g.ret = area.clone();
        g.ret_used = false;
        let src = g.func(&name, func);
        g.ret = None;
        funcs.push(format!(
            "// {}\n{}",
            js_comment(&func.module, &func.name),
            src?
        ));
        let glue = match &area {
            Some(a) if !g.ret_used => {
                let n = func
                    .sig
                    .params
                    .iter()
                    .map(|p| f.jsw(&p.repr).map(|j| j.len()))
                    .sum::<Result<usize>>()?;
                funcs.push(ret_js(&name, n, a));
                format!("{name}$r")
            }
            _ => name.clone(),
        };
        let suspends = matches!(func.op, plan::Op::Suspend | plan::Op::SuspendList);
        let value = if gc {
            let export = format!("f{i}");
            w.forwarder(&export, &format!("g{i}"), func, area.as_ref())?;
            glue_imports.push(format!("g{i}: {glue}"));
            if suspends {
                w.suspender(&format!("s{i}"), &export, true, &func.core.ty);
                format!("$B.s{i}")
            } else {
                format!("$B.{export}")
            }
        } else if suspends {
            w.suspender(&format!("s{i}"), &format!("g{i}"), false, &func.core.ty);
            glue_imports.push(format!("g{i}: {glue}"));
            format!("$B.s{i}")
        } else if let Some(a) = &area {
            let export = format!("f{i}");
            w.ret_shim(&export, &format!("r{i}"), &func.core.ty, a);
            glue_imports.push(format!("r{i}: {glue}"));
            format!("$B.{export}")
        } else if !func.core.spill.is_empty() {
            // `results = single` (§12): slot 0 returns, the rest spill.
            let n = func.core.ty.params.len();
            let ps: Vec<String> = (0..n).map(|j| format!("a{j}")).collect();
            // A status wrapper checks the spill itself, before its call,
            // where a fault is a fault rather than a status.
            let check = if func.status.is_some() {
                ""
            } else {
                "  $spillCheck();\n"
            };
            let mut body = format!(
                "function {name}$s({}) {{\n{check}  const r = {name}({});\n",
                ps.join(", "),
                ps.join(", ")
            );
            for (j, v) in func.core.spill.iter().enumerate() {
                let vt = spill_js(profile, v);
                let _ = writeln!(body, "  $B.push_{vt}(r[{}]);", j + 1);
            }
            body.push_str("  return r[0];\n}");
            funcs.push(body);
            format!("{name}$s")
        } else {
            name.clone()
        };
        // `throws = status` (§15): the bridge module catches what the
        // call throws and reports it as the leading status.
        let value = match func.status {
            Some(code) => {
                let inner = match value.strip_prefix("$B.") {
                    Some(f) => wat::Inner::Own(f.to_string()),
                    None => {
                        glue_imports.push(format!("u{i}: {value}"));
                        wat::Inner::Glue(format!("u{i}"))
                    }
                };
                w.status(&format!("t{i}"), &inner, &func.core, code);
                format!("$B.t{i}")
            }
            None => value,
        };
        // Under `refs = index` the language reaches it through slots (§13).
        let has_ref = |vs: &[ts_gen_abi::layout::ValType]| vs.iter().any(|v| l.lang_val(v) != *v);
        owned |= index && (has_ref(&ty.results) || has_ref(&spill));
        let value = if index && (has_ref(&ty.params) || has_ref(&ty.results)) {
            let export = format!("ix{i}");
            match value.strip_prefix("$B.") {
                Some(inner) => w.index_import(&export, inner, false, &ty),
                None => {
                    let glue = format!("ig{i}");
                    w.index_import(&export, &glue, true, &ty);
                    glue_imports.push(format!("{glue}: {value}"));
                }
            }
            format!("$B.{export}")
        } else {
            value
        };
        imports.push((func.module.clone(), func.name.clone(), value));
    }
    for t in &plan.tags {
        let v = g.tag_var(&t.layout);
        imports.push((t.module.clone(), t.name.clone(), v));
    }
    let (exports, esm) = g.exports()?;
    let outgoing = g.outgoing()?;
    for (i, r) in g.convs.iter().enumerate() {
        w.conv(i, r)?;
    }
    // Entries with GC positions, spilled results or a pending error go
    // through the bridge module, which translates GC positions out of and
    // into scratch, drains the spill and throws the error (§12, §15).
    let mut entries = Vec::new();
    for (key, sig) in &g.entries {
        let gc = sig
            .params
            .iter()
            .chain(&sig.results)
            .any(|p| f.has_gc(&p.repr));
        let lang = l.lang_core(&sig.core())?;
        spill_fits(&lang.spill, index, &|| format!("the export `{key}`"))?;
        let promising = entry::promising(&l, sig);
        let wrapped = gc || pending(profile, sig) || !lang.spill.is_empty();
        // Under `refs = index`, JS reaches it through `x{slot}` (§13), or
        // `e{slot}` when that wraps it.
        let direct = (wrapped && !promising) || gc;
        let indexed = index && !direct && (l.lang_ty(&lang.ty) != lang.ty || promising);
        owned |= index && lang.ty.params.iter().any(|v| v.is_ref());
        let mut slot = if direct {
            Some(w.entry(sig, !promising)?)
        } else if indexed {
            let n = w.entry_slot(&l.lang_ty(&lang.ty));
            w.index_entry(n, &lang.ty, promising && pending(profile, sig));
            Some(n)
        } else {
            None
        };
        // Under JSPI an entry returning a future may suspend, through a
        // root in the bridge module (§16).
        let root = if promising {
            let n = *slot.get_or_insert_with(|| w.entry_slot(&lang.ty));
            Some(w.root(sig, gc.then_some(n), n)?)
        } else {
            None
        };
        entries.push(Entry {
            key: key.clone(),
            slot,
            wrapped,
            indexed,
            root,
        });
    }
    // The language exports driving futures and loops (§16).
    let listens = plan
        .funcs
        .iter()
        .any(|f| matches!(f.op, plan::Op::AddListener | plan::Op::AddListenerList));
    let mut driving = Vec::new();
    if listens {
        driving.push(protocol::FUTURE_WAKE);
    }
    if g.loops {
        driving.extend([protocol::LOOP_TICK, protocol::LOOP_NEXT_SLEEP]);
    }
    let driving: Vec<(String, ts_gen_abi::layout::FuncType)> = driving
        .into_iter()
        .map(|d| {
            let ft = l.fixed_op(None, d).expect("a fixed export");
            (d.to_string(), ft)
        })
        .collect();
    check_entries(&l, &g, &driving, &m)?;
    if profile.results == Results::Single {
        glue_imports.push("spill_fault: $spillFault".into());
    }
    if profile.throws != Throws::Tag {
        glue_imports.push("throw_thunk: $throwThunk".into());
    }
    if profile.throws == Throws::Status {
        glue_imports.push("jstag: WebAssembly.JSTag".into());
        let flag = if profile.termination_flag {
            " || $flag()"
        } else {
            ""
        };
        glue_imports.push(format!(
            "terminated: () => ({}{flag} ? 1 : 0)",
            js::TERMINATED
        ));
    }
    if entries.iter().any(|e| e.root.is_some())
        || plan
            .funcs
            .iter()
            .any(|f| matches!(f.op, plan::Op::Suspend | plan::Op::SuspendList))
    {
        glue_imports.push("wait: new WebAssembly.Suspending($wait)".into());
        glue_imports.push("stash: $stash".into());
        glue_imports.push("unstash: $unstash".into());
        glue_imports.push("abandon: $abandon".into());
        if profile.stack == Stack::Bridge {
            glue_imports.push("rest: () => $K.rest()".into());
        }
    }
    check_exports(&l, &f, &plan, &g, &m)?;

    w.allocn = g.allocn;
    // What unwinds a call into the language is tested through the bridge
    // module (§15): an entry, the allocator, a wake, a tick or a drop.
    let enters = !g.entries.is_empty()
        || profile.memory.is_some()
        || listens
        || g.loops
        || !g.drops.is_empty();
    w.uncatchable = enters;
    if enters {
        glue_imports.push("throw_value: $throwValue".into());
    }
    let lang_allocs = m.imports.iter().any(|i| {
        i.module == protocol::TABLE
            && [
                protocol::TABLE_ALLOC,
                protocol::TABLE_FREE,
                protocol::TABLE_DUP,
                protocol::TABLE_IS_NULL,
                protocol::TABLE_COPY,
            ]
            .contains(&i.name.as_str())
    });
    w.table_alloc = index || g.talloc || lang_allocs;
    let frees = m
        .imports
        .iter()
        .any(|i| i.module == protocol::TABLE && i.name == protocol::TABLE_FREE);
    let dups = m
        .imports
        .iter()
        .any(|i| i.module == protocol::TABLE && i.name == protocol::TABLE_DUP);
    if (owned || dups || g.lang_slots) && !frees {
        warnings.push(format!(
            "the language receives table slots it owns (IR.md §11), but doesn't import `(\"{}\", \"{}\")` to free them",
            protocol::TABLE,
            protocol::TABLE_FREE
        ));
    }
    let table_alloc = w.table_alloc;
    let js_string = w.js_string;
    let wat_src = w.finish();
    let debug = |e: String| {
        if std::env::var_os("TW_DEBUG_WAT").is_some() {
            eprintln!("{wat_src}");
        }
        Error::Assemble(e)
    };
    let wasm = ::wat::parse_str(&wat_src).map_err(|e| debug(format!("{e:?}")))?;
    wasmparser::Validator::new_with_features(wasmparser::WasmFeatures::all())
        .validate_all(&wasm)
        .map_err(|e| debug(e.to_string()))?;

    let mut js = String::new();
    js.push_str("// Generated by ts-gen-bridge.\n");
    for (i, spec) in g.modules.iter().enumerate() {
        let _ = writeln!(js, "import * as $m{i} from {};", js_str(spec));
    }
    js.push('\n');
    let runtime_at = js.len();
    let _ = writeln!(
        js,
        "let $L = null;\nlet $S = null;\nlet $B = null;\nlet $X = null;\nconst $E = [];"
    );
    // Every call into the language checks that it hasn't terminated (§15):
    // by what unwound a call into it, judged here at the latest, or by the
    // language's own flag, which arrives with its exports. A check that
    // can't judge throws, which refuses the call.
    if profile.termination_flag {
        let _ = writeln!(js, "let $flag = () => false;");
    }
    if !g.entries.is_empty() || listens || g.loops || profile.jspi || !g.drops.is_empty() {
        let seen = "$aborted || ($unwound && $settle())";
        // Under JSPI the calls in flight reject where it's first seen,
        // their stacks left parked (§16).
        let terminate = |indent: &str| {
            if profile.jspi {
                format!("\n{indent}$terminate(e);")
            } else {
                String::new()
            }
        };
        let _ = if profile.termination_flag {
            // The flag is set again: its write may have failed.
            writeln!(
                js,
                "function $checkLive() {{\n  if ({seen}) {{\n    try {{\n      $setDead();\n    }} catch {{}}\n  }} else if (!$flag()) {{\n    return;\n  }}\n  const e = new Error(\"Module terminated\");{}\n  throw e;\n}}",
                terminate("  ")
            )
        } else {
            writeln!(
                js,
                "function $checkLive() {{\n  if ({seen}) {{\n    const e = new Error(\"Module terminated\");{}\n    throw e;\n  }}\n}}",
                terminate("    ")
            )
        };
    }
    // What unwinds the call is recorded first, which needs no stack (§15).
    let entered = |call: String| {
        format!("  try {{\n    {call};\n  }} catch (e) {{\n    $unwound = [e, $unwound];\n    $dead();\n    throw e;\n  }}")
    };
    if listens || g.loops || profile.jspi {
        let _ = writeln!(
            js,
            "function $live() {{\n  try {{\n    $checkLive();\n    return true;\n  }} catch {{\n    return false;\n  }}\n}}"
        );
    }
    if listens {
        let wake = prop("$X", &profile.export(protocol::FUTURE_WAKE));
        let _ = writeln!(
            js,
            "function $wake(w) {{\n  if (!$live()) return;\n{}\n}}",
            entered(format!("{wake}(w)"))
        );
    }
    if profile.jspi {
        // Once the language has terminated (§15), a parked stack stays
        // parked.
        let _ = writeln!(
            js,
            "// Resumes a parked suspension with `v` (§16).\nfunction $resume(r, v) {{\n  if ($live()) r(v);\n}}"
        );
    }
    if g.loops {
        let _ = writeln!(
            js,
            "const $loops = new $Loops((l, n) => {}(l, n), (l) => {}(l), $live);",
            prop("$X", &profile.export(protocol::LOOP_TICK)),
            prop("$X", &profile.export(protocol::LOOP_NEXT_SLEEP)),
        );
    }
    if !g.drops.is_empty() {
        // Finalizers skip the drop once the language has terminated (§15).
        let _ = writeln!(
            js,
            "function $drop(name, h) {{\n  try {{\n    $checkLive();\n  }} catch {{\n    return;\n  }}\n{}\n}}",
            entered("$X[name](h)".into())
        );
    }
    js.push('\n');
    for h in &g.handles {
        let _ = writeln!(js, "{h}");
    }
    for i in 0..g.classes.len() {
        let _ = writeln!(js, "let $cls{i} = null;");
    }
    let message = if profile.refs == Refs::Index {
        "i32"
    } else {
        "externref"
    };
    for (path, v, _) in &g.tags {
        let _ = writeln!(
            js,
            "// tag:{path}\nconst {v} = new WebAssembly.Tag({{ parameters: [\"i32\", \"{message}\"] }});"
        );
    }
    for h in &g.helpers {
        let _ = writeln!(js, "\n{h}");
    }
    for f in &funcs {
        let _ = writeln!(js, "\n{f}");
    }
    if !g.entries.is_empty() {
        let _ = writeln!(js, "\n{outgoing}");
    }
    js.push_str(&exports);
    if !opts.factory {
        js.push_str(&entry::export_list(&esm));
    }
    js.push('\n');
    let export = if opts.factory { "" } else { "export " };
    js.push_str(export);
    js.push_str(&instantiate(
        profile,
        &imports,
        &glue_imports,
        &entries,
        &g.classes,
        js_string,
        table_alloc,
    ));
    // Diagnostics: the scratch bump pointers, which every call restores.
    let _ = writeln!(
        js,
        "{export}function scratchUse() {{\n  return $S ? $S.mark() : null;\n}}"
    );
    if profile.results == Results::Single {
        let _ = writeln!(
            js,
            "{export}function spillEmpty() {{\n  return $B ? $B.spill_empty() === 1 : null;\n}}"
        );
    }
    // The live slots of the table's allocator (§14), for leak tests.
    let _ = writeln!(
        js,
        "{export}function tableLive() {{\n  return $B ? ($B.tlive ? $B.tlive() : 0) : null;\n}}"
    );
    let runtime = runtime::used(&js[runtime_at..]);
    js.insert_str(runtime_at, &format!("{runtime}\n"));
    if opts.factory {
        let mut fields = vec![
            "instantiate".to_string(),
            "scratchUse".to_string(),
            "tableLive".to_string(),
        ];
        if profile.results == Results::Single {
            fields.push("spillEmpty".into());
        }
        for (name, v) in &esm {
            if fields.iter().any(|f| f == name) {
                return Err(Error::Ir(format!(
                    "`{name}` is a bridge's own field under `--factory`, so it can't be an export"
                )));
            }
            // `__proto__: v` would set the prototype, not a property.
            let key = if name == "__proto__" {
                "[\"__proto__\"]".to_string()
            } else {
                entry::method_key(name)
            };
            fields.push(format!("{key}: {v}"));
        }
        let body = js.split_off(runtime_at);
        js.push_str("export function createBridge() {\n");
        for line in body.lines() {
            if !line.is_empty() {
                js.push_str("  ");
            }
            js.push_str(line);
            js.push('\n');
        }
        let _ = writeln!(js, "  return {{ {} }};\n}}", fields.join(", "));
    }
    Ok(Bridge {
        js,
        wat: wat_src,
        wasm,
        warnings,
    })
}

/// The layout approximations of the members the language imports and
/// exports.
fn warnings(l: &Layouts<'_>, plan: &Plan<'_>) -> Vec<String> {
    let mut out = Vec::new();
    l.take_warnings();
    let mut note = |at: String| {
        for w in l.take_warnings() {
            out.push(format!("{at}: {w}"));
        }
    };
    for func in &plan.funcs {
        if let plan::Op::Member(k) = &func.op {
            let _ = l.member(k, &[]);
            note(js_comment(&func.module, &func.name));
        }
    }
    for k in l.keys.members() {
        if k.role == ts_gen_abi::key::Role::Export {
            let _ = l.member(&k, &[]);
            note(format!("the export `{}`", k.key));
        }
    }
    out
}

/// The export `default` as an error names it: by the name the language
/// declares, after its default where that is a symbol (§19).
fn exported(p: &Profile, default: &str) -> String {
    let name = p.export(default);
    match p.export_of(&name) {
        Some(of) if of == default && name != default && p.name(default) == default => {
            format!("`{default}` (`{name}`)")
        }
        _ => format!("`{name}`"),
    }
}

fn js_comment(module: &str, name: &str) -> String {
    format!("(\"{module}\", \"{name}\")").replace('\n', " ")
}

/// The language must export what the conversions use (§11, §19).
fn check_exports(
    l: &Layouts<'_>,
    f: &Forms,
    plan: &Plan<'_>,
    g: &Glue<'_, '_>,
    m: &module::Module,
) -> Result<()> {
    use wasmparser::ExternalKind as K;
    let p = l.profile;
    let mut memory = false;
    let sigs = plan.funcs.iter().map(|func| &func.sig);
    for sig in sigs.chain(g.entries.iter().map(|(_, sig)| sig)) {
        for pos in sig.params.iter().chain(&sig.results) {
            uses(f, &pos.repr, &mut memory)?;
        }
    }
    let mut need = Vec::new();
    if memory {
        let memory = p.name(protocol::MEMORY);
        need.push((memory.to_string(), K::Memory, format!("`{memory}`")));
        for name in [protocol::REALLOC, protocol::FREE] {
            need.push((p.export(name), K::Func, exported(p, name)));
        }
    }
    for (name, kind, what) in need {
        if !m.exports(&name, kind) {
            return Err(Error::Module(format!("it must export {what} ({kind:?})")));
        }
    }
    // The table and its allocator were once the language's.
    let table = |n: &str| n == protocol::TABLE || n.starts_with(protocol::TABLE_GROUP);
    let named = m.exports.iter().filter_map(|(n, _, _)| p.export_of(n));
    if let Some(name) = named.into_iter().find(|n| table(n)) {
        return Err(Error::Module(format!(
            "it exports `{name}`, but the bridge defines `tw:table`, its bases and its allocator, which the language imports from `tw:table` (IR.md §14)"
        )));
    }
    if p.stack == Stack::Bridge {
        // §16: the bridge reads and writes the stack through them.
        let memory = p.name(protocol::MEMORY);
        if !m.exports(memory, K::Memory) {
            return Err(Error::Module(format!(
                "`stack = bridge` needs the memory exported as `{memory}`"
            )));
        }
        let name = p.name(protocol::STACK_POINTER);
        let ty = match p.memory {
            Some(MemoryWidth::M64) => wasmparser::ValType::I64,
            _ => wasmparser::ValType::I32,
        };
        if m.global(name) != Some((ty, true)) {
            return Err(Error::Module(format!(
                "`stack = bridge` needs an exported mutable `{ty}` global `{name}`"
            )));
        }
        // A per-thread static is given by its address.
        for name in p.tls.keys() {
            if m.global(name) != Some((ty, false)) {
                return Err(Error::Module(format!(
                    "`tls.{name}` needs an exported immutable `{ty}` global `{name}`"
                )));
            }
        }
    }
    if p.termination_flag {
        // §15: the address of a state byte with a memory, else the state.
        let name = p.export(protocol::TERMINATED);
        let want = match p.memory {
            Some(MemoryWidth::M64) => (wasmparser::ValType::I64, false),
            Some(MemoryWidth::M32) => (wasmparser::ValType::I32, false),
            None => (wasmparser::ValType::I32, true),
        };
        if m.global(&name) != Some(want) {
            let (ty, mutable) = want;
            let mutable = if mutable { "mutable" } else { "immutable" };
            return Err(Error::Module(format!(
                "the termination flag needs an exported {mutable} `{ty}` global {}",
                exported(p, protocol::TERMINATED)
            )));
        }
    }
    Ok(())
}

/// A spilled slot's `push_`/`pop_` name in the bridge module: a reference
/// under `refs = index` goes through its slot (§12).
fn spill_js(p: &Profile, v: &ts_gen_abi::layout::ValType) -> &'static str {
    let vt = ts_gen_abi::layout::spill_name(v).expect("a spill type");
    if p.refs == Refs::Index && v.is_ref() {
        "ref"
    } else {
        vt
    }
}

fn uses(f: &Forms, r: &ts_gen_abi::layout::Repr, memory: &mut bool) -> Result<()> {
    use ts_gen_abi::layout::{Kind, Lend};
    use ts_gen_abi::profile::{Carrier, StrCarrier};
    match &r.kind {
        Kind::Str {
            carrier: StrCarrier::Linear(_),
            ..
        }
        | Kind::Vec {
            carrier: Carrier::Linear,
            ..
        }
        | Kind::View {
            lend: Lend::Memory, ..
        } => *memory = true,
        Kind::Array { elem, carrier, .. } => {
            if *carrier == Carrier::Linear {
                *memory |= f.elem(elem, form::Space::Lang)?.size > 0;
            }
            if *carrier != Carrier::Host {
                uses(f, elem, memory)?;
            }
        }
        Kind::Tuple { elems, .. } => {
            for e in elems {
                uses(f, e, memory)?;
            }
        }
        Kind::Enum { layout, .. } => {
            for a in &layout.arms {
                for p in &a.payload {
                    uses(f, p, memory)?;
                }
            }
        }
        _ => {}
    }
    Ok(())
}

/// The language must export each entry and drop with the layout's type.
fn check_entries(
    l: &Layouts<'_>,
    g: &Glue<'_, '_>,
    driving: &[(String, ts_gen_abi::layout::FuncType)],
    m: &module::Module,
) -> Result<()> {
    let mut want: Vec<(&str, ts_gen_abi::layout::FuncType)> = Vec::new();
    for (name, ft) in driving {
        want.push((name, ft.clone()));
    }
    for (key, sig) in &g.entries {
        want.push((key, l.lang_ty(&l.lang_core(&sig.core())?.ty)));
    }
    for d in &g.drops {
        want.push((d, l.handle_op()?));
    }
    // A `rename` writes any name, another export's too.
    let p = l.profile;
    let fixed = [
        protocol::MEMORY,
        protocol::STACK_POINTER,
        protocol::REALLOC,
        protocol::FREE,
        protocol::TERMINATED,
    ];
    let mut names: std::collections::BTreeMap<String, &str> =
        p.tls.keys().map(|n| (n.clone(), &**n)).collect();
    for default in fixed.into_iter().chain(want.iter().map(|(n, _)| *n)) {
        match names.insert(p.export(default), default) {
            Some(other) if other != default => {
                return Err(Error::Profile(format!(
                    "`{other}` and `{default}` are both the export `{}`",
                    p.export(default)
                )));
            }
            _ => {}
        }
    }
    for (name, ft) in want {
        let Some(got) = m.export_func(&l.profile.export(name)) else {
            return Err(Error::Module(format!(
                "it must export {}",
                exported(l.profile, name)
            )));
        };
        let got = got?;
        let what = format!("the export `{name}`");
        plan::check(&what, &got.params, &ft.params)?;
        plan::check(&what, &got.results, &ft.results)?;
    }
    Ok(())
}

/// A language export the glue calls through `$E[i]`.
struct Entry {
    key: String,
    /// The bridge module's `entries` slot, for `e{slot}` or a root.
    slot: Option<usize>,
    /// Whether JS calls it through the bridge module's `e{slot}`.
    wrapped: bool,
    /// Whether the bridge module's `x{slot}` puts its references in slots.
    indexed: bool,
    /// Its root in the bridge module, `p{k}`, called through JSPI (§16).
    root: Option<usize>,
}

/// The return area's wrapper for a glue function returning an array.
fn ret_js(name: &str, n: usize, a: &wat::RetArea) -> String {
    let ps: Vec<String> = (0..n).map(|j| format!("a{j}")).collect();
    let mut body = format!(
        "function {name}$r({}) {{\n  const r = {name}({});\n  const ra = $ret();\n",
        ps.join(", "),
        ps.join(", ")
    );
    for (j, vt, off) in &a.slots {
        let at = if vt.ends_with("32") { off / 4 } else { off / 8 };
        let _ = writeln!(body, "  ra.{vt}[{at}] = r[{j}];");
    }
    let _ = write!(body, "  return r[{}];\n}}", a.direct);
    body
}

/// The spill's capacity: the table range below `const_base`, and the
/// numeric scratch slots. Under `refs = index` a reference is a slot number
/// on the numbers' stream, so it takes their room.
fn spill_fits(
    spill: &[ts_gen_abi::layout::ValType],
    index: bool,
    what: &dyn Fn() -> String,
) -> Result<()> {
    let refs = spill.iter().filter(|v| v.is_ref()).count() as u32;
    let nums = spill.len() as u32 - refs;
    let room = protocol::DEFAULT_CONST_BASE - protocol::DEFAULT_STACK_BASE;
    let fits = if index {
        refs + nums <= wat::SPILL_NUMBERS
    } else {
        refs <= room && nums <= wat::SPILL_NUMBERS
    };
    if !fits {
        let counts = if index {
            format!("{} references and numbers", refs + nums)
        } else {
            format!("{refs} references and {nums} numbers")
        };
        return Err(Error::Unsupported(format!(
            "{}: {counts} overflow the spill",
            what()
        )));
    }
    Ok(())
}

fn instantiate(
    p: &Profile,
    imports: &[(String, String, String)],
    glue: &[String],
    entries: &[Entry],
    classes: &[String],
    js_string: bool,
    table_alloc: bool,
) -> String {
    let names = format!(
        "{{ memory: {}, realloc: {}, free: {} }}",
        js_str(p.name(protocol::MEMORY)),
        js_str(&p.export(protocol::REALLOC)),
        js_str(&p.export(protocol::FREE)),
    );
    let mut s = String::new();
    let mut modules: Vec<&str> = Vec::new();
    for (m, _, _) in imports {
        if !modules.contains(&m.as_str()) {
            modules.push(m);
        }
    }
    let _ = writeln!(
        s,
        "function instantiate(language, bridge, imports = {{}}) {{"
    );
    let _ = writeln!(
        s,
        "  if ($B) throw new Error(\"this bridge is already instantiated\");"
    );
    for (i, c) in classes.iter().enumerate() {
        let _ = writeln!(s, "  $cls{i} = $class({c});");
    }
    let js_string_imports = if js_string {
        "\n    \"wasm:js-string\": {\n      length: (s) => s.length,\n      fromCharCodeArray: (a, start, end) => {\n        let out = \"\";\n        for (let i = start; i < end; i++) out += String.fromCharCode($B.a16get(a, i));\n        return out;\n      },\n      intoCharCodeArray: (s, a, start) => {\n        for (let i = 0; i < s.length; i++) $B.a16set(a, start + i, s.charCodeAt(i));\n        return s.length;\n      },\n    },"
    } else {
        ""
    };
    let _ = writeln!(
        s,
        "  $B = new WebAssembly.Instance(bridge, {{\n    \"{}\": {{ {} }},{js_string_imports}\n  }}).exports;",
        wat::GLUE,
        glue.join(", ")
    );
    let _ = writeln!(s, "  $S = new $Scratch($B);");
    // The bridge defines `tw:table` (§14), so the constants are in place
    // before the language's start function runs.
    let _ = writeln!(
        s,
        "  $constants($B.ttable, {});",
        protocol::DEFAULT_CONST_BASE
    );
    let _ = writeln!(
        s,
        "  const instance = new WebAssembly.Instance(language, {{\n    ...imports,"
    );
    let mut table = vec![
        (protocol::TABLE_TABLE, "ttable"),
        (protocol::TABLE_STACK_BASE, "stack_base"),
        (protocol::TABLE_CONST_BASE, "const_base"),
        (protocol::TABLE_HEAP_BASE, "heap_base"),
    ];
    if table_alloc {
        table.extend([
            (protocol::TABLE_ALLOC, "talloc"),
            (protocol::TABLE_FREE, "tfree"),
            (protocol::TABLE_DUP, "tdup"),
            (protocol::TABLE_IS_NULL, "tisnull"),
            (protocol::TABLE_COPY, "tcopy"),
        ]);
    }
    if let Some(module) = &p.mangle {
        // The one module (§19), with the embedder's own imports of it.
        let module = js_str(module);
        let _ = writeln!(s, "    {module}: {{\n      ...imports?.[{module}],");
        let table = table
            .iter()
            .map(|(n, v)| (protocol::TABLE, *n, format!("$B.{v}")));
        let imports = imports.iter().map(|(m, n, v)| (&**m, &**n, v.clone()));
        for (m, n, v) in table.chain(imports) {
            let _ = writeln!(s, "      {}: {v},", p.import(m, n).name);
        }
        let _ = writeln!(s, "    }},");
    } else {
        let table: Vec<String> = table.iter().map(|(n, v)| format!("{n}: $B.{v}")).collect();
        let _ = writeln!(
            s,
            "    {}: {{ {} }},",
            js_str(protocol::TABLE),
            table.join(", ")
        );
        for m in modules {
            let _ = writeln!(s, "    {}: {{", js_str(m));
            for (mm, n, v) in imports {
                if mm == m {
                    let _ = writeln!(s, "      {}: {v},", js_str(n));
                }
            }
            let _ = writeln!(s, "    }},");
        }
    }
    let _ = writeln!(s, "  }});");
    let _ = writeln!(s, "  $X = instance.exports;");
    for (i, e) in entries.iter().enumerate() {
        let f = prop("$X", &p.export(&e.key));
        if let Some(n) = e.slot {
            let _ = writeln!(s, "  $B.entries.set({n}, {f});");
        }
        let f = match (e.root, e.slot) {
            (Some(k), _) => format!("$B.p{k}"),
            (None, Some(n)) if e.wrapped => format!("$B.e{n}"),
            (None, Some(n)) if e.indexed => format!("$B.x{n}"),
            _ => f,
        };
        if e.root.is_some() {
            let _ = writeln!(s, "  $E[{i}] = $promising({f});");
        } else {
            let _ = writeln!(s, "  $E[{i}] = {f};");
        }
    }
    if p.memory.is_some() {
        let wide = p.memory == Some(MemoryWidth::M64);
        let _ = writeln!(
            s,
            "  $L = new $Lang(instance.exports, {names}, {wide}, $B.ttable);"
        );
    }
    if p.stack == Stack::Bridge {
        // The stack's top is its pointer before any call (§16), and a
        // thread's first statics are what they hold then.
        let tls: Vec<String> = p
            .tls
            .iter()
            .map(|(name, bytes)| format!("[{}, {bytes}]", prop("instance.exports", name)))
            .collect();
        let _ = writeln!(
            s,
            "  $K = new $Stack($L, {}, [{}]);",
            prop("instance.exports", p.name(protocol::STACK_POINTER)),
            tls.join(", ")
        );
    }
    if p.termination_flag {
        let g = prop("instance.exports", &p.export(protocol::TERMINATED));
        let state = if p.memory.is_some() {
            format!("$L.u8()[Number({g}.value)]")
        } else {
            format!("{g}.value")
        };
        let _ = writeln!(s, "  $flag = () => {state} !== {};", protocol::LIVE);
        let _ = writeln!(
            s,
            "  $setDead = () => {{\n    {state} = {};\n  }};",
            protocol::TERMINATED_STATE
        );
    }
    let _ = writeln!(s, "  return instance;");
    s.push_str("}\n\n");
    s
}
