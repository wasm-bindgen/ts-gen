//! Bridge fixtures: each `tests/fixtures/<name>/` has an `ir.ts`, an
//! optional `profile`, an optional empty `factory` (generating with
//! `Options::factory`), optional extra Node flags in `node`, and a
//! `test.mjs`. A variant holds a `base` naming another fixture, and takes
//! from it each file it doesn't have itself. The language module is the
//! fixture's `lang.wat` (with `{RUNTIME}` standing for the runtime below), or by default a pass-through module that imports
//! every IR member (and each `protocol` line) and re-exports it as
//! `call:<key>` (`call:<group>:<name>` for protocol imports), over the counting runtime in `tests/runtime.wat`.
//!
//! Each fixture runs again as its mangled twin (`mangled::<name>`): the
//! same language module with its imports and exports renamed as
//! `mangle = env` has them (IR.md §19), under the same `test.mjs`.
//!
//! The generated glue and bridge module are snapshots under
//! `tests/snapshots/<name>.{js,wat}` (`BLESS=1` rewrites them). Then Node
//! 26+ runs `test.mjs` next to the generated files. Without Node the
//! runtime half is skipped locally, and fails under `CI`.

use std::fmt::Write;
use std::path::{Path, PathBuf};
use std::process::Command;

use std::cell::RefCell;
use ts_gen_abi::ir::Ir;
use ts_gen_abi::json::{self, Json};
use ts_gen_abi::key::{Keys, Role};

use ts_gen_abi::layout::{spill_name, Def, FuncType, Heap, Layouts, Storage, ValType};
use ts_gen_abi::profile::{MemoryWidth, Profile, Refs, Results, Throws};
use ts_gen_abi::resolve::Context;
use ts_gen_abi::{protocol, text};

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests")
}

/// GC type definitions in first-use order, each a singleton rec group, as
/// the bridge declares them.
#[derive(Default)]
struct Types(Vec<Def>);

impl Types {
    fn ty(&mut self, v: &ValType) -> String {
        let ValType::Ref(r) = v else {
            return v.to_string();
        };
        let heap = match &r.heap {
            Heap::Extern => {
                return if r.nullable {
                    "externref"
                } else {
                    "(ref extern)"
                }
                .into()
            }
            Heap::Any => return if r.nullable { "anyref" } else { "(ref any)" }.into(),
            Heap::Def(_) => {
                let mut ds = Vec::new();
                v.defs(&mut ds);
                for d in &ds {
                    if !self.0.contains(d) {
                        self.0.push(d.clone());
                    }
                }
                let d = ds.last().unwrap();
                format!("$d{}", self.0.iter().position(|x| x == d).unwrap())
            }
        };
        if r.nullable {
            format!("(ref null {heap})")
        } else {
            format!("(ref {heap})")
        }
    }

    fn storage(&mut self, s: &Storage) -> String {
        match s {
            Storage::I8 => "i8".into(),
            Storage::I16 => "i16".into(),
            Storage::Val(v) => self.ty(v),
        }
    }

    fn sig(&mut self, f: &FuncType) -> String {
        let mut s = String::new();
        if !f.params.is_empty() {
            let ps: Vec<String> = f.params.iter().map(|v| self.ty(v)).collect();
            let _ = write!(s, " (param {})", ps.join(" "));
        }
        if !f.results.is_empty() {
            let rs: Vec<String> = f.results.iter().map(|v| self.ty(v)).collect();
            let _ = write!(s, " (result {})", rs.join(" "));
        }
        s
    }

    fn decls(&mut self) -> String {
        let mut out = String::new();
        let mut i = 0;
        while i < self.0.len() {
            let body = match self.0[i].clone() {
                Def::Array(e) => format!("(array (mut {}))", self.storage(&e)),
                Def::Struct(fs) => {
                    let fs: Vec<String> = fs
                        .iter()
                        .map(|f| format!(" (field {})", self.storage(f)))
                        .collect();
                    format!("(struct{})", fs.concat())
                }
            };
            let _ = writeln!(out, "  (type $d{i} {body})");
            i += 1;
        }
        out
    }
}

fn wat_str(s: &str) -> String {
    let mut out = String::from("\"");
    for b in s.bytes() {
        match b {
            b'"' | b'\\' => {
                out.push('\\');
                out.push(b as char);
            }
            0x20..=0x7e => out.push(b as char),
            b => {
                let _ = write!(out, "\\{b:02x}");
            }
        }
    }
    out.push('"');
    out
}

thread_local! {
    /// The runtime the pass-through module embeds, when not `runtime.wat`.
    static RUNTIME: RefCell<Option<String>> = const { RefCell::new(None) };
}

fn is_ref(v: &ValType) -> bool {
    matches!(v, ValType::Ref(r) if r.heap == Heap::Extern)
}

/// A reference of bridge type `v` out of the language's slot at `at`.
fn take(v: &ValType, at: &str) -> String {
    if matches!(v, ValType::Ref(r) if !r.nullable) {
        format!(" (ref.as_non_null (call $ltake {at}))")
    } else {
        format!(" (call $ltake {at})")
    }
}

/// The pass-through language module.
fn passthrough(ir: &Ir, libs: &[Ir], profile: &Profile, protocol: &str) -> String {
    let libs = ts_gen_abi::resolve::libs_for(ir, libs).expect("libs");
    let l = Layouts::with_libs(ir, &libs, profile);
    let keys = Keys::with_libs(ir, &libs);
    let mut imports = String::new();
    let mut funcs = String::new();
    let mut n = 0;
    let mut tags = Vec::new();
    let mut tag_imports = String::new();
    let mut tag_exports = String::new();
    let types = RefCell::new(Types::default());
    // Under `results = single` the forwarders keep the full signature for
    // the JS test, popping the spilled slots after an import's slot 0 and
    // pushing them before an export returns slot 0.
    let index = profile.refs == Refs::Index;
    if profile.results == Results::Single {
        for vt in protocol::SPILL_TYPES {
            if index && vt == "externref" {
                continue;
            }
            let _ = writeln!(
                imports,
                "  (import \"tw:ret\" \"{vt}\" (func $ret_{vt} (result {vt})))"
            );
            let _ = writeln!(
                imports,
                "  (import \"tw:ret\" \"push:{vt}\" (func $push_{vt} (param {vt})))"
            );
            // For the JS test to leave the spill dirty.
            let _ = writeln!(
                funcs,
                "  (func (export \"test:push:{vt}\") (param {vt}) (call $push_{vt} (local.get 0)))"
            );
        }
    }
    let lang = |f: &FuncType| l.lang_core(f).unwrap_or_else(|e| panic!("{f}: {e}"));
    // `loops` (benchmarks): each import also gets `loop:<export>(n, args…)`,
    // calling it `n` times from Wasm so a measurement has no JS → Wasm hop.
    let loops = protocol.lines().any(|l| l.trim() == "loops");
    let mut add = |module: &str,
                   name: &str,
                   export: &str,
                   f: &FuncType,
                   imports: &mut String,
                   funcs: &mut String| {
        let lc = lang(f);
        let isig = types.borrow_mut().sig(&l.lang_ty(&lc.ty));
        let sig = types.borrow_mut().sig(f);
        let _ = writeln!(
            imports,
            "  (import {} {} (func $i{n}{isig}))",
            wat_str(module),
            wat_str(name)
        );
        // Under `refs = index` (§13) a reference argument goes in a slot
        // for the call, and a reference result comes out of the language's
        // slot.
        let mut locals = String::new();
        let mut body = String::new();
        let mut frees = String::new();
        for (i, v) in f.params.iter().enumerate() {
            if index && is_ref(v) {
                let _ = write!(locals, " (local $s{i} i32)");
                let _ = write!(body, " (local.tee $s{i} (call $lput (local.get {i})))");
                let _ = write!(frees, " (call $tfree (local.get $s{i}) (i32.const 1))");
            } else {
                let _ = write!(body, " (local.get {i})");
            }
        }
        let _ = write!(body, " (call $i{n})");
        if index {
            for (j, v) in lc.ty.results.iter().enumerate() {
                let t = types.borrow_mut().ty(&l.lang_val(v));
                let _ = write!(locals, " (local $r{j} {t})");
            }
            for j in (0..lc.ty.results.len()).rev() {
                let _ = write!(body, " (local.set $r{j})");
            }
            for (j, v) in lc.ty.results.iter().enumerate() {
                if is_ref(v) {
                    body.push_str(&take(v, &format!("(local.get $r{j})")));
                } else {
                    let _ = write!(body, " (local.get $r{j})");
                }
            }
        }
        for v in &lc.spill {
            if index && is_ref(v) {
                body.push_str(&take(v, "(call $ret_i32)"));
                continue;
            }
            let vt = spill_name(v).unwrap();
            let _ = write!(body, " (call $ret_{vt})");
            if matches!(v, ValType::Ref(r) if !r.nullable) {
                body.push_str(" ref.as_non_null");
            }
        }
        if !frees.is_empty() {
            // The argument slots are freed on the way out, thrown or not.
            let rs: Vec<String> = f.results.iter().map(|v| types.borrow_mut().ty(v)).collect();
            let rs = if rs.is_empty() {
                String::new()
            } else {
                format!(" (result {})", rs.join(" "))
            };
            locals.push_str(" (local $e exnref)");
            body = format!(
                " (block $done{rs} (local.set $e (block $h (result exnref) (try_table{rs} (catch_all_ref $h){body}) (br $done))){frees} (throw_ref (local.get $e))){frees}"
            );
        }
        let _ = writeln!(
            funcs,
            "  (func (export {}){sig}{locals}{body})",
            wat_str(&format!("call:{export}"))
        );
        if loops {
            let lt = l.lang_ty(&lc.ty);
            let mut ps = String::from(" (param i32)");
            let mut args = String::new();
            for (i, v) in lt.params.iter().enumerate() {
                let _ = write!(ps, " (param {})", types.borrow_mut().ty(v));
                let _ = write!(args, " (local.get {})", i + 1);
            }
            // A slot result is freed, as the language owns it.
            let mut drops = String::new();
            for v in lc.ty.results.iter().rev() {
                if index && is_ref(v) {
                    drops.push_str(" (local.set $t) (call $tfree (local.get $t) (i32.const 1))");
                } else {
                    drops.push_str(" drop");
                }
            }
            for v in &lc.spill {
                if index && is_ref(v) {
                    drops.push_str(" (call $tfree (call $ret_i32) (i32.const 1))");
                } else {
                    let _ = write!(drops, " (call $ret_{}) drop", spill_name(v).unwrap());
                }
            }
            let _ = writeln!(
                funcs,
                "  (func (export {}){ps} (local $i i32) (local $t i32) (block $b (loop $l (br_if $b (i32.ge_u (local.get $i) (local.get 0))){args} (call $i{n}){drops} (local.set $i (i32.add (local.get $i) (i32.const 1))) (br $l))))",
                wat_str(&format!("loop:{export}"))
            );
        }
        n += 1;
    };
    // An export forwards to the JS test's `("test:impl", key)`.
    let mut x = 0;
    let mut export = |key: &str, f: &FuncType, imports: &mut String, funcs: &mut String| {
        let lc = lang(f);
        let sig = types.borrow_mut().sig(f);
        let esig = types.borrow_mut().sig(&l.lang_ty(&lc.ty));
        let _ = writeln!(
            imports,
            "  (import \"test:impl\" {} (func $x{x}{sig}))",
            wat_str(key)
        );
        // Under `refs = index` the arguments' slots are the language's, and
        // the results' the bridge's (§13).
        let mut body = String::new();
        for (i, v) in f.params.iter().enumerate() {
            if index && is_ref(v) {
                body.push_str(&take(v, &format!("(local.get {i})")));
            } else {
                let _ = write!(body, " (local.get {i})");
            }
        }
        let _ = write!(body, " (call $x{x})");
        let put = |j: usize, v: &ValType| {
            if index && is_ref(v) {
                format!("(call $lput (local.get $r{j}))")
            } else {
                format!("(local.get $r{j})")
            }
        };
        if !lc.spill.is_empty() || index {
            let mut locals = String::new();
            for (j, v) in f.results.iter().enumerate() {
                let t = types.borrow_mut().ty(v);
                let _ = write!(locals, " (local $r{j} {t})");
            }
            for j in (0..f.results.len()).rev() {
                let _ = write!(body, " (local.set $r{j})");
            }
            let direct = lc.ty.results.len();
            for (j, v) in lc.spill.iter().enumerate() {
                let vt = if index && is_ref(v) {
                    "i32"
                } else {
                    spill_name(v).unwrap()
                };
                let _ = write!(body, " (call $push_{vt} {})", put(j + direct, v));
            }
            for (j, v) in f.results.iter().enumerate().take(direct) {
                let _ = write!(body, " {}", put(j, v));
            }
            body = format!("{locals}{body}");
        }
        let _ = writeln!(funcs, "  (func (export {}){esig}{body})", wat_str(key));
        x += 1;
    };
    // `export mono <key>`: a mono variant exported in place of the erased
    // generic member.
    let monos: Vec<&str> = protocol
        .lines()
        .filter_map(|l| l.trim().strip_prefix("export mono "))
        .collect();
    let split = |key: &str| {
        let open = key.find('<').expect("type arguments");
        let close = key.find(">(").expect("type arguments");
        let base = format!("{}{}", &key[..open], &key[close + 1..]);
        let targs = match text::parse_type(&format!("T<{}>", &key[open + 1..close])).unwrap() {
            ts_gen_abi::ir::Type::Named(r) => r.args,
            _ => unreachable!(),
        };
        (base, targs)
    };
    for k in keys.members() {
        if k.role != Role::Export {
            continue;
        }
        let variants: Vec<&str> = monos
            .iter()
            .copied()
            .filter(|m| split(m).0 == k.key)
            .collect();
        if variants.is_empty() {
            let sig = l
                .member(&k, &[])
                .unwrap_or_else(|e| panic!("{}: {e}", k.key));
            export(&k.key, &sig.core(), &mut imports, &mut funcs);
        }
        for v in variants {
            let sig = l
                .member(&k, &split(v).1)
                .unwrap_or_else(|e| panic!("{v}: {e}"));
            export(v, &sig.core(), &mut imports, &mut funcs);
        }
    }
    for line in protocol.lines().map(str::trim) {
        let Some(name) = line.strip_prefix("export ") else {
            continue;
        };
        if name.starts_with("mono ") {
            continue;
        }
        let cx = Context::default();
        let f = if let Some(f) = l.fixed_op(None, name) {
            f
        } else if let Some(t) = name.strip_prefix("tw:call:") {
            match text::parse_type(t).unwrap_or_else(|e| panic!("{t}: {e}")) {
                ts_gen_abi::ir::Type::Fn(f) => l.trampoline(&f, &cx).unwrap().core(),
                _ => panic!("{t}: not a function type"),
            }
        } else {
            l.handle_op().unwrap()
        };
        export(name, &f, &mut imports, &mut funcs);
    }
    for k in keys.members().into_iter().chain(keys.lib_members()) {
        let Role::Import(module) = &k.role else {
            continue;
        };
        let sig = l
            .member(&k, &[])
            .unwrap_or_else(|e| panic!("{}: {e}", k.key));
        // Under `throws = status` an import leads its results with the
        // status, which the forwarder returns to the JS test.
        add(
            module,
            &k.key,
            &k.key,
            &l.status(&sig.core()),
            &mut imports,
            &mut funcs,
        );
        // Every arm variant a parameter's enum derives.
        for (key, tys) in ts_gen_abi::union::variants(&keys, &k) {
            let sig = l
                .member_as(&k, &[], Some(&tys))
                .unwrap_or_else(|e| panic!("{key}: {e}"));
            add(
                module,
                &key,
                &key,
                &l.status(&sig.core()),
                &mut imports,
                &mut funcs,
            );
        }
    }
    for line in protocol
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#') && !l.starts_with("export "))
        .filter(|l| *l != "probes" && *l != "loops")
    {
        let (module, name) = line.split_once(' ').unwrap_or((line, ""));
        let cx = Context::default();
        // `mono <module> <key>`: a mono variant of a generic member.
        if module == "mono" {
            let (module, key) = name.split_once(' ').expect("`mono module key`");
            let open = key.find('<').expect("type arguments");
            let close = key.find(">(").expect("type arguments");
            let base = format!("{}{}", &key[..open], &key[close + 1..]);
            let targs = match text::parse_type(&format!("T<{}>", &key[open + 1..close])).unwrap() {
                ts_gen_abi::ir::Type::Named(r) => r.args,
                _ => unreachable!(),
            };
            // The generic member, or an arm variant of one.
            let (k, over) = keys
                .members()
                .into_iter()
                .find_map(|k| match k.key == base {
                    true => Some((k, None)),
                    false => ts_gen_abi::union::variants(&keys, &k)
                        .into_iter()
                        .find(|(v, _)| *v == base)
                        .map(|(_, tys)| (k, Some(tys))),
                })
                .unwrap_or_else(|| panic!("no member {base}"));
            let f = l.status(&l.member_as(&k, &targs, over.as_deref()).unwrap().core());
            add(module, key, key, &f, &mut imports, &mut funcs);
            continue;
        }
        let ty = |s: &str| text::parse_type(s).unwrap_or_else(|e| panic!("{s}: {e}"));
        let f = match module {
            "tw:box" => l.box_(&ty(name), &cx).unwrap().core(),
            "tw:unbox" | "tw:unboxUnchecked" => l.unbox(&ty(name), &cx).unwrap().core(),
            "tw:is" | "tw:const" => l.fixed_op(Some(module), name).unwrap(),
            "tw:arr" if name == "len" => FuncType {
                params: vec![ValType::EXTERNREF],
                results: vec![ValType::I32],
            },
            "tw:tryUnbox" => l.try_unbox(&ty(name), &cx).unwrap().core(),
            "tw:new" => {
                let k = l
                    .keys
                    .members()
                    .into_iter()
                    .find(|k| k.key == name && k.role == ts_gen_abi::key::Role::Export)
                    .unwrap_or_else(|| panic!("{name}: no such constructor"));
                l.construct(&k).unwrap().core()
            }
            "tw:arr" => l
                .arr_get(&ty(&name["get<".len()..name.len() - 1]), &cx)
                .unwrap()
                .core(),
            "tw:destroy" => l.handle_op().unwrap(),
            "tw:future" | "tw:loop" => {
                let arg = |p: &str| name.strip_prefix(p).and_then(|n| n.strip_suffix('>'));
                let path = |e: &str| match ty(e) {
                    ts_gen_abi::ir::Type::Named(r) => r.path,
                    _ => panic!("{e}"),
                };
                if let Some(f) = l.fixed_op(Some(module), name) {
                    f
                } else if name == "states" {
                    l.future_states().unwrap().core()
                } else if name == "add_listener_list" || name == "remove_listener_list" {
                    l.future_listener_list().unwrap().core()
                } else if let Some(s) = arg("get<") {
                    let (t, e) = protocol::split_future_subject(s);
                    l.future_get(&ty(t), &path(e), &cx).unwrap().core()
                } else if let Some(t) = arg("resolve<") {
                    l.future_resolve(&ty(t), &cx).unwrap().core()
                } else if let Some(e) = arg("error<") {
                    l.future_error(&path(e), &cx).unwrap().core()
                } else if let Some(e) = arg("reject<") {
                    l.future_reject(&path(e), &cx).unwrap().core()
                } else {
                    panic!("{module} {name}")
                }
            }
            "tw:call" => match ty(name) {
                ts_gen_abi::ir::Type::Fn(f) => l.call_import(&f, &cx).unwrap().core(),
                _ => panic!("{name}: not a function type"),
            },
            "tw:instanceof" => FuncType {
                params: vec![ValType::EXTERNREF],
                results: vec![ValType::I32],
            },
            "tw:tag" => {
                let p = match ty(name) {
                    ts_gen_abi::ir::Type::Named(r) => r.path,
                    _ => panic!("{name}"),
                };
                let params = l.tag(&p, &cx).unwrap();
                let sig = types.borrow_mut().sig(&l.lang_ty(&FuncType {
                    params,
                    results: Vec::new(),
                }));
                let t = tags.len();
                tags.push(());
                let _ = writeln!(
                    tag_imports,
                    "  (import \"tw:tag\" {} (tag $tag{t}{sig}))",
                    wat_str(name)
                );
                let _ = writeln!(
                    tag_exports,
                    "  (export {} (tag $tag{t}))",
                    wat_str(&format!("tag:{name}"))
                );
                continue;
            }
            // `throws = status`: the exception itself, taken or rethrown.
            "tw:err" if name == "get:" || name == "set:" => {
                let ex = vec![ValType::EXTERNREF];
                if name == "get:" {
                    FuncType {
                        params: Vec::new(),
                        results: ex,
                    }
                } else {
                    FuncType {
                        params: ex,
                        results: Vec::new(),
                    }
                }
            }
            "tw:err" => {
                let (set, e) = match name.strip_prefix("set:") {
                    Some(e) => (true, e),
                    None => (false, name),
                };
                let p = match ty(e) {
                    ts_gen_abi::ir::Type::Named(r) => r.path,
                    _ => panic!("{e}"),
                };
                let wire = l.tag(&p, &cx).unwrap();
                if set {
                    FuncType {
                        params: wire,
                        results: Vec::new(),
                    }
                } else {
                    // Under `throws = status` it reads the reported one.
                    let params = match profile.throws {
                        Throws::Status => Vec::new(),
                        _ => vec![ValType::EXTERNREF],
                    };
                    FuncType {
                        params,
                        results: wire,
                    }
                }
            }
            m => panic!("unknown protocol group {m}"),
        };
        let f = if protocol::reports_status(module, name) {
            l.status(&f)
        } else {
            f
        };
        let group = module.trim_start_matches("tw:");
        add(
            module,
            name,
            &format!("{group}:{name}"),
            &f,
            &mut imports,
            &mut funcs,
        );
    }
    let (p, mem) = match profile.memory {
        Some(MemoryWidth::M64) => ("i64", "i64"),
        _ => ("i32", ""),
    };
    let mut runtime = RUNTIME
        .with(|r| r.borrow().clone())
        .unwrap_or_else(|| std::fs::read_to_string(root().join("runtime.wat")).unwrap())
        .replace("{P}", p)
        .replace("{MEM}", mem);
    for name in [protocol::MEMORY, protocol::REALLOC, protocol::FREE] {
        runtime = runtime.replace(
            &format!("(export {})", wat_str(name)),
            &format!("(export {})", wat_str(profile.name(name))),
        );
    }
    if profile.termination_flag {
        // With a memory, the address of a state byte below the allocator's
        // first block; without one, the state itself.
        let g = if profile.memory.is_some() {
            format!("{p} ({p}.const 8)")
        } else {
            "(mut i32) (i32.const 0)".into()
        };
        let _ = writeln!(
            runtime,
            "  (global (export {}) {g})",
            wat_str(profile.name(protocol::TERMINATED))
        );
    }
    // `probes`: GC helpers for the JS test, which can't make or test an
    // `i31ref` or a struct itself.
    if protocol.lines().any(|l| l.trim() == "probes") {
        funcs.push_str(concat!(
            "  (type $probe (struct (field i32)))\n",
            "  (func (export \"test:isI31\") (param externref) (result i32)\n",
            "    (ref.test (ref i31) (any.convert_extern (local.get 0))))\n",
            "  (func (export \"test:i31\") (param i32) (result externref)\n",
            "    (extern.convert_any (ref.i31 (local.get 0))))\n",
            "  (func (export \"test:struct\") (result anyref) (struct.new $probe (i32.const 0)))\n",
        ));
    }
    if index {
        runtime.push_str("  (global (export \"test:index\") i32 (i32.const 1))\n");
    }
    let decls = types.borrow_mut().decls();
    format!("(module\n{decls}{tag_imports}{imports}{runtime}{funcs}{tag_exports})\n")
}

fn node() -> Option<PathBuf> {
    if let Ok(n) = std::env::var("NODE") {
        return Some(n.into());
    }
    let nvm = dirs_home().join(".nvm/versions/node");
    let mut best: Option<(u32, PathBuf)> = None;
    if let Ok(rd) = std::fs::read_dir(&nvm) {
        for e in rd.flatten() {
            let name = e.file_name().to_string_lossy().to_string();
            let major: u32 = name
                .trim_start_matches('v')
                .split('.')
                .next()
                .and_then(|m| m.parse().ok())
                .unwrap_or(0);
            let bin = e.path().join("bin/node");
            if major >= 26 && bin.exists() && best.as_ref().is_none_or(|(m, _)| major > *m) {
                best = Some((major, bin));
            }
        }
    }
    if let Some((_, b)) = best {
        return Some(b);
    }
    let out = Command::new("node").arg("--version").output().ok()?;
    let v = String::from_utf8_lossy(&out.stdout);
    let major: u32 = v
        .trim()
        .trim_start_matches('v')
        .split('.')
        .next()?
        .parse()
        .ok()?;
    (major >= 26).then(|| "node".into())
}

fn dirs_home() -> PathBuf {
    std::env::var("HOME").map(PathBuf::from).unwrap_or_default()
}

fn snapshot(name: &str, ext: &str, got: &str) {
    let path = root().join("snapshots").join(format!("{name}.{ext}"));
    if std::env::var("BLESS").is_ok() {
        std::fs::write(&path, got).unwrap();
        return;
    }
    same(&path, got);
}

fn same(path: &Path, got: &str) {
    let want = std::fs::read_to_string(path).unwrap_or_default();
    if want != got {
        let diff = similar::TextDiff::from_lines(want.as_str(), got);
        let mut s = String::new();
        for c in diff.iter_all_changes() {
            let sign = match c.tag() {
                similar::ChangeTag::Delete => "-",
                similar::ChangeTag::Insert => "+",
                similar::ChangeTag::Equal => continue,
            };
            let _ = write!(s, "{sign}{c}");
        }
        panic!(
            "snapshot {} differs (BLESS=1 to update):\n{s}",
            path.display()
        );
    }
}

/// The exports the toolchain names (§19), which are read as written: one
/// a `rename` gives, the stack pointer and a `tls` export.
fn written(profile: &Profile) -> Vec<String> {
    let renamed = profile.renames.values().cloned();
    let stack = [profile.name(protocol::STACK_POINTER).to_string()];
    renamed
        .chain(stack)
        .chain(profile.tls.keys().cloned())
        .collect()
}

/// The language module as `mangle` has it (§19): every import but the
/// tests' own (`test:`) in the one module under its symbol, and every
/// export under its symbol but the memory, those [`written`] and the tests'
/// own (`call:`, `test:`, `tag:`). With `aliased` an export keeps its name
/// too, for the test to read, which the glue doesn't ([`ONLY`]). Without,
/// the tests' own imports are of the one module too, as an embedder's.
fn mangled(wasm: &[u8], profile: &Profile, aliased: bool) -> Vec<u8> {
    use wasm_encoder::reencode::{Error, Reencode};
    struct Mangle<'a>(&'a Profile, bool);
    impl Reencode for Mangle<'_> {
        type Error = std::convert::Infallible;

        fn parse_import_section(
            &mut self,
            imports: &mut wasm_encoder::ImportSection,
            section: wasmparser::ImportSectionReader<'_>,
        ) -> Result<(), Error<Self::Error>> {
            for i in section.into_imports() {
                let i = i?;
                let ty = self.entity_type(i.ty)?;
                let module = self.0.mangle.as_deref().unwrap();
                match i.module.starts_with("test:") {
                    true if self.1 => imports.import(i.module, i.name, ty),
                    true => imports.import(module, i.name, ty),
                    false => {
                        let to = self.0.import(i.module, i.name);
                        imports.import(&to.module, &to.name, ty)
                    }
                };
            }
            Ok(())
        }

        fn parse_export(
            &mut self,
            exports: &mut wasm_encoder::ExportSection,
            e: wasmparser::Export<'_>,
        ) -> Result<(), Error<Self::Error>> {
            let kind = self.export_kind(e.kind)?;
            let index = self.external_index(e.kind, e.index)?;
            let own = ["call:", "test:", "tag:"]
                .iter()
                .any(|p| e.name.starts_with(p));
            let kept = own
                || e.kind == wasmparser::ExternalKind::Memory
                || written(self.0).iter().any(|w| w == e.name);
            if kept || self.1 {
                exports.export(e.name, kind, index);
            }
            if !kept {
                exports.export(&ts_gen_abi::mangle::export(e.name), kind, index);
            }
            Ok(())
        }
    }
    let mut module = wasm_encoder::Module::new();
    Mangle(profile, aliased)
        .parse_core_module(&mut module, wasmparser::Parser::new(0), wasm)
        .unwrap_or_else(|e| panic!("mangling the language module: {e}"));
    module.finish()
}

/// A twin's glue reads the language's exports through this, so one it
/// reads by a name that is neither its symbol nor `$written` fails the
/// test.
const ONLY: &str = r#"
function $only(exports) {
  return new Proxy(exports, {
    get(target, name) {
      const value = target[name];
      const symbol = typeof name !== "string" || name.startsWith("twx__") || $written.includes(name);
      if (value !== undefined && !symbol && !(value instanceof WebAssembly.Memory)) {
        throw new Error(`the glue read the export \`${name}\` unmangled`);
      }
      return value;
    },
  });
}
"#;

/// The fixture `name`, then those it takes what it lacks from, nearest
/// first: its `base`'s.
fn lineage(name: &str) -> Vec<PathBuf> {
    let dir = root().join("fixtures").join(name);
    let mut dirs = vec![dir.clone()];
    if let Ok(of) = std::fs::read_to_string(dir.join("base")) {
        dirs.extend(lineage(of.trim()));
    }
    dirs
}

fn read_ir(dirs: &[PathBuf]) -> Ir {
    let src = dirs
        .iter()
        .find_map(|d| std::fs::read_to_string(d.join("ir.ts")).ok())
        .expect("ir.ts");
    text::parse(&src).unwrap_or_else(|e| panic!("ir.ts: {e}"))
}

fn fixture(name: &str) {
    run(name, false);
}

/// The fixture over its language module as `mangle = env` has it.
fn twin(name: &str) {
    run(name, true);
}

fn run(name: &str, twin: bool) {
    let dirs = lineage(name);
    let read = |f: &str| {
        dirs.iter()
            .find_map(|d| std::fs::read_to_string(d.join(f)).ok())
    };
    let ir = read_ir(&dirs);
    let mut profile = match read("profile") {
        Some(p) => Profile::parse(&p).unwrap_or_else(|e| panic!("profile: {e}")),
        None => Profile::all_linear(),
    };
    if twin && profile.mangle.is_some() {
        return;
    }
    let libs: Vec<Ir> = read("lib.ts")
        .map(|l| text::parse(&l).unwrap_or_else(|e| panic!("lib.ts: {e}")))
        .into_iter()
        .collect();
    let lang_src = match read("lang.wat") {
        // A hand-written language over the counting runtime.
        Some(w) => w.replace(
            "{RUNTIME}",
            &std::fs::read_to_string(root().join("runtime.wat"))
                .unwrap()
                .replace("{P}", "i32")
                .replace("{MEM}", ""),
        ),
        None => passthrough(&ir, &libs, &profile, &read("protocol").unwrap_or_default()),
    };
    let lang_src = match read("shared") {
        Some(_) => lang_src.replace(
            "(memory (export \"memory\")  1)",
            "(memory (export \"memory\") 1 256 shared)",
        ),
        None => lang_src,
    };
    let lang = wat::parse_str(&lang_src).unwrap_or_else(|e| panic!("lang.wat: {e}\n{lang_src}"));
    let lang = match (&profile.mangle, twin) {
        (Some(_), _) => mangled(&lang, &profile, false),
        (None, true) => {
            profile.mangle = Some("env".into());
            mangled(&lang, &profile, true)
        }
        (None, false) => lang,
    };
    let opts = ts_gen_bridge::Options {
        factory: read("factory").is_some(),
    };
    let bridge = ts_gen_bridge::generate_opts(&ir, &libs, &profile, &lang, opts)
        .unwrap_or_else(|e| panic!("{name}: {e}"));
    let name = &match twin {
        true => format!("{name}-mangled"),
        false => {
            snapshot(name, "js", &bridge.js);
            snapshot(name, "wat", &bridge.wat);
            if !bridge.warnings.is_empty() {
                snapshot(name, "warnings", &(bridge.warnings.join("\n") + "\n"));
            }
            name.to_string()
        }
    };

    let Some(node) = node() else {
        if std::env::var("CI").is_ok() {
            panic!("Node 26+ is required under CI");
        }
        eprintln!("skipping the {name} runtime test: no Node 26+");
        return;
    };
    let out = Path::new(env!("CARGO_TARGET_TMPDIR"))
        .join("bridge")
        .join(name);
    let _ = std::fs::remove_dir_all(&out);
    std::fs::create_dir_all(&out).unwrap();
    for d in dirs.iter().rev() {
        for e in std::fs::read_dir(d).unwrap().flatten() {
            let p = e.path();
            if p.extension().is_some_and(|x| x == "mjs") {
                std::fs::copy(&p, out.join(e.file_name())).unwrap();
            }
        }
    }
    std::fs::copy(root().join("harness.mjs"), out.join("harness.mjs")).unwrap();
    // Introspected, the glue exports the bridge module's instance too.
    let js = match read("introspect") {
        Some(_) => bridge.js.replace("let $B = null;", "export let $B = null;"),
        None => bridge.js.clone(),
    };
    let js = match twin {
        true => {
            assert!(js.contains("$X = instance.exports;"), "{name}");
            let written: Vec<String> = written(&profile).iter().map(|w| wat_str(w)).collect();
            let written = format!("const $written = [{}];\n", written.join(", "));
            js.replace("instance.exports", "$only(instance.exports)") + ONLY + &written
        }
        false => js,
    };
    std::fs::write(out.join("bridge.js"), &js).unwrap();
    let wasm = match read("introspect") {
        Some(_) => {
            let mut w = bridge.wat.clone();
            for g in ["rb", "rlen", "tcap", "qhead", "mask"] {
                w = w.replace(
                    &format!("(global ${g} (mut i32)"),
                    &format!("(global ${g} (export \"test:{g}\") (mut i32)"),
                );
            }
            // A memory that can't grow past 32 pages, for the exact grow
            // a records move falls back on.
            let max = w.replace(
                "(memory $m (export \"memory\") 1)",
                "(memory $m (export \"memory\") 1 32)",
            );
            std::fs::write(out.join("bridge-max.wasm"), wat::parse_str(&max).unwrap()).unwrap();
            wat::parse_str(&w).unwrap()
        }
        None => bridge.wasm.clone(),
    };
    std::fs::write(out.join("bridge.wasm"), &wasm).unwrap();
    std::fs::write(out.join("lang.wasm"), &lang).unwrap();
    let flags = read("node").unwrap_or_default();
    let run = Command::new(&node)
        .arg("--expose-gc")
        .args(flags.split_whitespace())
        .arg("test.mjs")
        .current_dir(&out)
        .output()
        .unwrap();
    if !run.status.success() {
        panic!(
            "{name}: test.mjs failed\n--- stdout\n{}\n--- stderr\n{}",
            String::from_utf8_lossy(&run.stdout),
            String::from_utf8_lossy(&run.stderr)
        );
    }
}

macro_rules! fixtures {
    ($($name:ident => $dir:literal,)*) => {
        $(
            #[test]
            fn $name() {
                fixture($dir);
            }
        )*

        mod mangled {
            $(
                #[test]
                fn $name() {
                    super::twin($dir);
                }
            )*
        }
    };
}

fixtures! {
    scalars => "scalars",
    sequences => "sequences",
    enums => "enums",
    classes => "classes",
    errors => "errors",
    eh_modern => "eh-modern",
    eh_legacy => "eh-legacy",
    boxes => "boxes",
    boxes_null => "boxes-null",
    unchecked => "unchecked",
    bytes => "bytes",
    bytes_untrusted => "bytes-untrusted",
    bytes_off => "bytes-off",
    trusted => "trusted",
    trusted_gc => "trusted-gc",
    trusted_carrier => "trusted-carrier",
    memory64 => "memory64",
    all_gc => "all-gc",
    gc_wtf16 => "gc-wtf16",
    renames => "renames",
    mangle => "mangle",
    js_names => "js-names",
    host_str => "host-str",
    handles => "handles",
    handles_gc => "handles-gc",
    all_host => "all-host",
    host_depth => "host-depth",
    host_depth_trusted => "host-depth-trusted",
    mixed_host => "mixed-host",
    libs => "libs",
    libs_shadow => "libs-shadow",
    async_ => "async",
    async_gc => "async-gc",
    generics => "generics",
    generics_gc => "generics-gc",
    mixed_gc => "mixed-gc",
    linear_wat => "linear-wat",
    handles64 => "handles64",
    single => "single",
    single_gc => "single-gc",
    mono_exports => "mono-exports",
    single_faults => "single-faults",
    single_linear => "single-linear",
    linear_wtf16 => "linear-wtf16",
    nested_enums => "nested-enums",
    absent_classes => "absent-classes",
    absent_classes_host => "absent-classes-host",
    instances => "instances",
    erased_futures => "erased-futures",
    erased_futures_gc => "erased-futures-gc",
    erased_callbacks => "erased-callbacks",
    erased_callbacks_gc => "erased-callbacks-gc",
    factory => "factory",
    jspi => "jspi",
    jspi_gc => "jspi-gc",
    jspi_gc_legacy => "jspi-gc-legacy",
    jspi_terminated => "jspi-terminated",
    rest_callbacks => "rest-callbacks",
    never => "never",
    never_rejects => "never-rejects",
    constructor_values => "constructor-values",
    object_constructors => "object-constructors",
    unit => "unit",
    table_alloc => "table-alloc",
    index_spill => "index-spill",
    single_sequences => "single-sequences",
    table_model => "table-model",
    table_scratch => "table-scratch",
    table_stack => "table-stack",
    index_jspi => "index-jspi",
    index_table_ops => "index-table-ops",
    index_table_ops_unchecked => "index-table-ops-unchecked",
    index_legacy => "index-legacy",
    index_classes => "index-classes",
    index_sequences => "index-sequences",
    index_enums => "index-enums",
    index_errors => "index-errors",
    index_boxes => "index-boxes",
    index_async => "index-async",
    index_handles => "index-handles",
    index_generics => "index-generics",
    index_unions => "index-unions",
    index_nullability => "index-nullability",
    index_memory64 => "index-memory64",
    index_callbacks => "index-callbacks",
    index_single => "index-single",
    index_single_async => "index-single-async",
    index_unchecked => "index-unchecked",
    shared_views => "shared-views",
    nullability => "nullability",
    symbols => "symbols",
    accessors => "accessors",
    recursive_callbacks => "recursive-callbacks",
    unions => "unions",
    status => "status",
    status_single => "status-single",
    status_index => "status-index",
    js_errors => "js-errors",
    jspi_reenter => "jspi-reenter",
    jspi_stack => "jspi-stack",
    jspi_stack_language => "jspi-stack-language",
    jspi_stack_js => "jspi-stack-js",
    jspi_stack64 => "jspi-stack64",
    jspi_stack_high => "jspi-stack-high",
    jspi_tls => "jspi-tls",
    jspi_tls_shared => "jspi-tls-shared",
    jspi_tls64 => "jspi-tls64",
    status_jspi_terminated => "status-jspi-terminated",
    status_terminated => "status-terminated",
    status_jspi_single => "status-jspi-single",
    status_jspi_park => "status-jspi-park",
    status_jspi => "status-jspi",
    status_jspi_index => "status-jspi-index",
    status_gc => "status-gc",
    terminate => "terminate",
    terminate_flag => "terminate-flag",
    terminate_gc => "terminate-gc",
    terminate_gc_flag => "terminate-gc-flag",
    terminate_legacy => "terminate-legacy",
    terminate_index => "terminate-index",
    terminate_js => "terminate-js",
    terminate_status => "terminate-status",
    terminate_status_flag => "terminate-status-flag",
    terminate_deep => "terminate-deep",
    terminate_deep_flag => "terminate-deep-flag",
    structs => "structs",
    structs_gc => "structs-gc",
    structs_host => "structs-host",
    structs_untrusted => "structs-untrusted",
    structs_off => "structs-off",
    structs_host_untrusted => "structs-host-untrusted",
}

/// A global import's glue tests its result against the type only when
/// trusted bindings are validated (§10).
#[test]
fn trusted_import_results_have_no_type_test() {
    let dir = root().join("fixtures").join("trusted");
    let read = |f: &str| std::fs::read_to_string(dir.join(f)).unwrap();
    let ir = text::parse(&read("ir.ts")).unwrap();
    let protocol = read("protocol");
    let tests = [
        "$int(",
        "$num(",
        "$str(",
        "$typed(",
        "$array(",
        "$tuple(",
        "$instance(",
        "$fn(",
        "$fail(",
    ];
    let tested = |validation: &str| {
        let profile = Profile::parse(&format!("all-linear\nvalidation = {validation}\n")).unwrap();
        let lang = wat::parse_str(passthrough(&ir, &[], &profile, &protocol)).unwrap();
        let js = ts_gen_bridge::generate_opts(&ir, &[], &profile, &lang, Default::default())
            .unwrap()
            .js;
        js.split("\n// (\"")
            .filter(|f| f.starts_with("tw:js/global\""))
            .filter_map(|f| f.split("\n}\n").next())
            .any(|f| tests.iter().any(|t| f.contains(t)))
    };
    assert!(tested("on"));
    assert!(!tested("untrusted"));
    assert!(!tested("off"));
}

#[test]
fn ignores_embedder_imports_it_cannot_type() {
    // Kotlin's own js_code imports take its GC structs.
    let lang = wat::parse_str(
        r#"(module
  (import "js_code" "kotlin.internal" (func (param structref)))
  (import "tw:js/global" "f()" (func))
)"#,
    )
    .unwrap();
    let ir = ts_gen_abi::text::parse("ir 1;\nf();\n").unwrap();
    let p = ts_gen_abi::profile::Profile::all_host();
    ts_gen_bridge::generate(&ir, &p, &lang).unwrap();
    let bad = wat::parse_str(
        r#"(module
  (import "tw:js/global" "f()" (func (param structref)))
)"#,
    )
    .unwrap();
    let e = ts_gen_bridge::generate(&ir, &p, &bad)
        .err()
        .unwrap()
        .to_string();
    assert!(
        e.contains("(\"tw:js/global\", \"f()\"): language module: the heap type"),
        "{e}"
    );
}

/// Under `mangle` (§19) the bridge provides the one module's symbols
/// alone, and reads no export that isn't one but what the profile gives
/// as written.
#[test]
fn a_mangled_module_has_only_symbols() {
    let ir = text::parse("ir 1;\nclass C { f(v: str): u32; }").unwrap();
    let p = Profile::parse("mangle = env").unwrap();
    let f = "(func (param externref i32 i32) (result i32))";
    let key = "twi__tw_3ajs_2fglobal__C_23f_28str_29";
    let exports = "(memory (export \"memory\") 1) \
         (func (export \"twx__tw_3arealloc\") (param i32 i32 i32 i32) (result i32) unreachable) \
         (func (export \"twx__tw_3afree\") (param i32 i32 i32))";
    let err = |body: &str| {
        let lang = wat::parse_str(format!("(module {body})")).unwrap();
        match ts_gen_bridge::generate(&ir, &p, &lang) {
            Ok(_) => String::new(),
            Err(e) => e.to_string(),
        }
    };
    let import = |module: &str, name: &str| format!("(import \"{module}\" \"{name}\" {f})");
    assert_eq!(err(&format!("{} {exports}", import("env", key))), "");
    // The embedder's are of its own modules, or no symbols.
    let embedder = "(import \"js_code\" \"f\" (func)) \
         (import \"env\" \"host_log\" (func (param i32))) \
         (import \"env\" \"__stack_pointer\" (global (mut i32)))";
    assert_eq!(
        err(&format!("{embedder} {} {exports}", import("env", key))),
        ""
    );
    // What the toolchain names is read as written: the memory, whatever
    // it is renamed to, and an export a `rename` gives.
    let renamed =
        Profile::parse("rename.memory = twx__mem, rename.tw:free = __free, mangle = env").unwrap();
    let lang = |free: &str| {
        let exports = exports
            .replace("\"memory\"", "\"twx__mem\"")
            .replace("twx__tw_3afree", free);
        let lang = format!("(module {} {exports})", import("env", key));
        match ts_gen_bridge::generate(&ir, &renamed, &wat::parse_str(lang).unwrap()) {
            Ok(_) => String::new(),
            Err(e) => e.to_string(),
        }
    };
    assert_eq!(lang("__free"), "");
    let e = lang("twx___5f_5ffree");
    assert!(e.contains("it must export `__free` (Func)"), "{e}");
    // So a `rename` can write another export's name.
    for (profile, want) in [
        (
            "rename.tw:free = twx__tw_3arealloc, mangle = env",
            "profile: `tw:realloc` and `tw:free` are both the export `twx__tw_3arealloc`",
        ),
        (
            "rename.tw:free = alloc, rename.tw:realloc = alloc",
            "profile: `tw:realloc` and `tw:free` are both the export `alloc`",
        ),
        (
            "rename.tw:free = memory, mangle = env",
            "profile: `memory` and `tw:free` are both the export `memory`",
        ),
    ] {
        let p = Profile::parse(profile).unwrap();
        let e = ts_gen_bridge::generate(&ir, &p, &wat::parse_str("(module)").unwrap());
        assert_eq!(e.err().unwrap().to_string(), want);
    }
    for (body, want) in [
        (
            import("env", "twi__tw_3Ajs_2fglobal__C_23f_28str_29"),
            "(\"env\", \"twi__tw_3Ajs_2fglobal__C_23f_28str_29\"): not a mangled import",
        ),
        (
            import("tw:js/global", "C#f(str)"),
            "(\"tw:js/global\", \"C#f(str)\"): under `mangle = env` the language imports it as (\"env\", \"twi__tw_3ajs_2fglobal__C_23f_28str_29\")",
        ),
        (
            import("env", "twi__js_5fcode__f"),
            "(\"js_code\", \"f\"): no IR member or protocol operation is of this module",
        ),
        (
            import("env", "twi__tw_3ajs_2fglobal__C_23g_28_29"),
            "(\"tw:js/global\", \"C#g()\"): no IR member or protocol operation",
        ),
        (
            format!("{} {exports} (func (export \"twx__a-b\"))", import("env", key)),
            "the export `twx__a-b`: not a mangled export",
        ),
        (
            format!(
                "{} {}",
                import("env", key),
                exports.replace("twx__tw_3afree", "tw:free")
            ),
            "it must export `tw:free` (`twx__tw_3afree`)",
        ),
        (
            format!(
                "{} {}",
                import("env", key),
                exports.replace("\"memory\"", "\"twx__memory\"")
            ),
            "it must export `memory` (Memory)",
        ),
    ] {
        let e = err(&body);
        assert!(e.contains(want), "{e}");
    }
}

#[test]
fn termination_flag_needs_its_global() {
    let ir = text::parse("ir 1;\nclass C { f(): u32; }").unwrap();
    let lang = |global: &str| {
        wat::parse_str(format!(
            "(module (import \"tw:js/global\" \"C#f()\" (func (param externref) (result i32))) {global})"
        ))
        .unwrap()
    };
    let p = Profile::parse("termination = on").unwrap();
    let err = |g: &str| match ts_gen_bridge::generate(&ir, &p, &lang(g)) {
        Ok(_) => String::new(),
        Err(e) => e.to_string(),
    };
    let want = "the termination flag needs an exported immutable `i32` global `tw:terminated`";
    assert!(err("").contains(want), "{}", err(""));
    assert!(err("(global (export \"tw:terminated\") (mut i32) (i32.const 8))").contains(want));
    assert_eq!(
        err("(global (export \"tw:terminated\") i32 (i32.const 8))"),
        ""
    );
    let gc = Profile::parse("all-gc\ntermination = on").unwrap();
    let r = ts_gen_bridge::generate(
        &ir,
        &gc,
        &lang("(global (export \"tw:terminated\") (mut i32) (i32.const 0))"),
    );
    assert!(r.is_ok(), "{:?}", r.err().map(|e| e.to_string()));
}

#[test]
fn suspend_needs_jspi() {
    let ir = text::parse("ir 1;\nclass C { f(): u32; }").unwrap();
    let err = |name: &str, ty: &str, p: &str| {
        let lang = wat::parse_str(format!(
            "(module (import \"tw:future\" \"{name}\" (func {ty})) (memory (export \"memory\") 1))"
        ))
        .unwrap();
        match ts_gen_bridge::generate(&ir, &Profile::parse(p).unwrap(), &lang) {
            Ok(_) => String::new(),
            Err(e) => e.to_string(),
        }
    };
    let suspend = "(param externref) (result i32)";
    let race = "(param i32 i32) (result i32)";
    assert!(
        err("suspend", suspend, "all-linear").contains("`suspend` needs `jspi = on`"),
        "{}",
        err("suspend", suspend, "all-linear")
    );
    assert!(err("suspend_list", race, "all-linear").contains("`suspend_list` needs `jspi = on`"));
    assert_eq!(err("suspend", suspend, "jspi = on"), "");
    assert_eq!(err("suspend_list", race, "jspi = on"), "");
}

/// `stack = bridge` (§16) reads the language's stack through its memory
/// and its stack pointer, a mutable global of the pointer's type, under
/// the profile's name for it.
#[test]
fn stack_needs_its_pointer() {
    let ir = text::parse("ir 1;\nclass C { f(): u32; }").unwrap();
    let err = |exports: &str, p: &str| {
        let lang = wat::parse_str(format!("(module {exports})")).unwrap();
        match ts_gen_bridge::generate(&ir, &Profile::parse(p).unwrap(), &lang) {
            Ok(_) => String::new(),
            Err(e) => e.to_string(),
        }
    };
    let memory = "(memory (export \"memory\") 1)";
    let sp =
        |name: &str, ty: &str| format!("{memory} (global (export \"{name}\") {ty} (i32.const 0))");
    let stack = "jspi = on, stack = bridge";
    let needs = "`stack = bridge` needs an exported mutable `i32` global `__stack_pointer`";
    assert!(err(memory, stack).contains(needs), "{}", err(memory, stack));
    assert!(err(&sp("__stack_pointer", "i32"), stack).contains(needs));
    assert!(err(&sp("__stack_pointer", "(mut i64)"), stack).contains(needs));
    assert!(err(
        "(global (export \"__stack_pointer\") (mut i32) (i32.const 0))",
        stack
    )
    .contains("`stack = bridge` needs the memory exported as `memory`"));
    assert_eq!(err(&sp("__stack_pointer", "(mut i32)"), stack), "");
    assert_eq!(err(memory, "jspi = on"), "");
    let renamed = format!("{stack}, rename.__stack_pointer = sp");
    assert!(err(&sp("__stack_pointer", "(mut i32)"), &renamed)
        .contains("an exported mutable `i32` global `sp`"));
    assert_eq!(err(&sp("sp", "(mut i32)"), &renamed), "");
    let wide = "(memory (export \"memory\") i64 1) (global (export \"__stack_pointer\") (mut i64) (i64.const 0))";
    assert_eq!(err(wide, &format!("memory = 64, {stack}")), "");

    // A per-thread static is an immutable global of the pointer's type,
    // its address, under the language's own name.
    let tls = format!("{stack}, tls.arena = 8");
    let with = |arena: &str| format!("{} {arena}", sp("__stack_pointer", "(mut i32)"));
    let needs = "`tls.arena` needs an exported immutable `i32` global `arena`";
    assert!(
        err(&with(""), &tls).contains(needs),
        "{}",
        err(&with(""), &tls)
    );
    let mutable = "(global (export \"arena\") (mut i32) (i32.const 64))";
    assert!(err(&with(mutable), &tls).contains(needs));
    let wide_arena = "(global (export \"arena\") i64 (i64.const 64))";
    assert!(err(&with(wide_arena), &tls).contains(needs));
    assert_eq!(
        err(
            &with("(global (export \"arena\") i32 (i32.const 64))"),
            &tls
        ),
        ""
    );
    assert_eq!(
        err(
            &format!("{wide} {wide_arena}"),
            &format!("memory = 64, {tls}")
        ),
        ""
    );
}

/// The bridge defines `tw:table` (§14): the language imports it, and an
/// export left over from when it was the language's is an error.
#[test]
fn the_table_is_the_bridges() {
    let ir = text::parse("ir 1;\nclass C { f(): u32; }").unwrap();
    let f = "(import \"tw:js/global\" \"C#f()\" (func (param externref) (result i32)))";
    let err = |module: &str| {
        let lang = wat::parse_str(format!("(module {f} {module})")).unwrap();
        match ts_gen_bridge::generate(&ir, &Profile::all_linear(), &lang) {
            Ok(_) => String::new(),
            Err(e) => e.to_string(),
        }
    };
    let imports = "(import \"tw:table\" \"table\" (table 132 externref)) (import \"tw:table\" \"heap_base\" (global i32)) (import \"tw:table\" \"alloc\" (func (param i32) (result i32))) (import \"tw:table\" \"free\" (func (param i32 i32)))";
    assert_eq!(err(imports), "");
    assert!(err("(import \"tw:table\" \"table\" (table 133 externref))")
        .contains("the table starts at 132 slots"));
    assert!(err("(import \"tw:table\" \"table\" (table 1 funcref))")
        .contains("the table holds `externref`"));
    assert!(
        err("(import \"tw:table\" \"table\" (table i64 1 externref))").contains("32-bit indexed")
    );
    assert!(
        err("(import \"tw:table\" \"heap_base\" (global (mut i32)))")
            .contains("a base is an immutable `i32` global")
    );
    assert!(err("(import \"tw:table\" \"alloc\" (func (param i32)))")
        .contains("the language declares (), the layout is (i32)"));
    assert!(err("(import \"tw:table\" \"grow\" (func))").contains("not a table operation"));
    // The live count is the glue's diagnostic, not the language's.
    assert!(
        err("(import \"tw:table\" \"live\" (func (result i32)))").contains("not a table operation")
    );
    assert!(
        err("(import \"tw:table\" \"table\" (table 132 1000 externref))")
            .contains("can't declare one")
    );
    // A language handed slots it owns is warned when it can't free them.
    let ir = text::parse("ir 1;\nclass R {}\nclass C { f(): R; }").unwrap();
    let warned = |free: &str| {
        let lang = format!(
            "(module (import \"tw:js/global\" \"C#f()\" (func (param i32) (result i32))) {free})"
        );
        let p = Profile::parse("all-linear\nrefs = index").unwrap();
        let b = ts_gen_bridge::generate(&ir, &p, &wat::parse_str(lang).unwrap()).unwrap();
        b.warnings
            .iter()
            .any(|w| w.contains("doesn't import `(\"tw:table\", \"free\")`"))
    };
    assert!(warned(""));
    assert!(!warned(
        "(import \"tw:table\" \"free\" (func (param i32 i32)))"
    ));
    for old in [
        "(table (export \"tw:table\") 132 externref)",
        "(func (export \"tw:table/alloc\") (param i32) (result i32) unreachable)",
        "(global (export \"tw:table/heap_base\") i32 (i32.const 132))",
    ] {
        assert!(
            err(old).contains("the bridge defines `tw:table`"),
            "{}",
            err(old)
        );
    }
    let renamed = Profile::parse("rename.tw:table/alloc = __talloc").unwrap_err();
    assert!(
        renamed
            .to_string()
            .contains("the bridge defines `tw:table`"),
        "{renamed}"
    );
}

#[test]
fn recursive_types_are_errors() {
    let ir = text::parse("ir 1;\nclass C { f(): u32; }\nexport namespace u { g(): u32; }").unwrap();
    let err = |module: &str| {
        let lang = wat::parse_str(format!("(module {module})")).unwrap();
        match ts_gen_bridge::generate(&ir, &Profile::all_gc(), &lang) {
            Ok(_) => String::new(),
            Err(e) => e.to_string(),
        }
    };
    let l = "(type $l (struct (field i32) (field (ref null $l))))";
    let a = "(type $a (array (mut (ref null $a))))";
    let g = "(func (export \"u.g()\") (result i32) i32.const 0)";
    let import = format!(
        "{l} (import \"tw:js/global\" \"C#f()\" (func (param (ref null $l)) (result i32))) {g}"
    );
    assert!(err(&import).contains("type 0 is recursive, which the ABI can't name"));
    let export = format!("{a} (func (export \"u.g()\") (result (ref null $a)) ref.null $a)");
    assert!(err(&export).contains("type 0 is recursive, which the ABI can't name"));
    // The embedder's imports may use any type.
    assert_eq!(
        err(&format!(
            "{l} (import \"env\" \"f\" (func (param (ref null $l)))) {g}"
        )),
        ""
    );
}

#[test]
fn exports_need_their_conversions() {
    let err = |ir: &str, module: &str| {
        let ir = text::parse(&format!(
            "ir 1;\nclass C {{ }}\nexport namespace util {{ {ir} }}"
        ))
        .unwrap();
        let lang = wat::parse_str(format!("(module {module})")).unwrap();
        match ts_gen_bridge::generate(&ir, &Profile::all_linear(), &lang) {
            Ok(_) => String::new(),
            Err(e) => e.to_string(),
        }
    };
    let memory = "(memory (export \"memory\") 1) (func (export \"tw:realloc\") (param i32 i32 i32 i32) (result i32) i32.const 0) (func (export \"tw:free\") (param i32 i32 i32))";
    let len = |m: &str| {
        err(
            "len(s: str): u32;",
            &format!(
                "(func (export \"util.len(str)\") (param i32 i32) (result i32) i32.const 0) {m}"
            ),
        )
    };
    assert!(
        len("").contains("it must export `memory` (Memory)"),
        "{}",
        len("")
    );
    assert_eq!(len(memory), "");
    let count = |m: &str| {
        err(
            "count(xs: arr<C>): u32;",
            &format!("(func (export \"util.count(arr<C>)\") (param i32 i32) (result i32) i32.const 0) {m}"),
        )
    };
    // The bridge's `tw:table` holds the elements' references.
    assert_eq!(count(memory), "");
}

#[test]
fn spill_and_js_throws_need_their_settings() {
    let ir = text::parse(
        "ir 1;\nenum E extends err { @js(instance = RangeError) R(Str); }\nclass C { f(): (u32, str); }",
    )
    .unwrap();
    let err = |profile: &str, module: &str| {
        let p = Profile::parse(profile).unwrap();
        let lang = wat::parse_str(format!("(module {module})")).unwrap();
        match ts_gen_bridge::generate(&ir, &p, &lang) {
            Ok(_) => String::new(),
            Err(e) => e.to_string(),
        }
    };
    let pop = "(import \"tw:ret\" \"i32\" (func (result i32)))";
    assert!(err("all-host", pop).contains("the spill needs `results = single`"));
    assert_eq!(err("all-host\nresults = single", pop), "");
    let read = "(import \"tw:err\" \"E\" (func (param externref) (result i32 externref)))";
    assert!(err("all-host", read).contains("`tw:err` needs `throws = js`"));
    assert_eq!(err("all-host\nthrows = js", read), "");
    let tag = "(import \"tw:tag\" \"E\" (tag (param i32 externref)))";
    assert!(err("all-host\nthrows = js", tag).contains("`throws = js` uses no tags"));
    // Slot 0 only: the rest spill.
    let f = |results: &str| {
        format!("(import \"tw:js/global\" \"C#f()\" (func (param externref) (result {results})))")
    };
    assert_eq!(err("all-host\nresults = single", &f("i32")), "");
    assert!(err("all-host\nresults = single", &f("i32 externref")).contains("C#f()"));
    let index = "(import \"tw:ret\" \"externref\" (func (result externref)))";
    assert!(err("results = single\nrefs = index", index)
        .contains("a spilled reference is an `i32` slot"));
    // Under `refs = index` a spilled reference is a number, so the two
    // share the numbers' room.
    let many = format!(
        "ir 1;\nclass Request {{}}\nclass C {{ many(): ({}Request); }}",
        "u32, ".repeat(65)
    );
    let ir = text::parse(&many).unwrap();
    let gen = |profile: &str| {
        let p = Profile::parse(profile).unwrap();
        let lang = wat::parse_str(passthrough(&ir, &[], &p, "")).unwrap();
        ts_gen_bridge::generate(&ir, &p, &lang)
            .map(|_| ())
            .map_err(|e| e.to_string())
    };
    assert_eq!(gen("all-linear\nresults = single"), Ok(()));
    assert!(gen("all-linear\nresults = single\nrefs = index")
        .unwrap_err()
        .contains("65 references and numbers overflow the spill"));
    // `throws = status`: no tags, `("tw:err", E)` takes no exception, the
    // exception itself crosses only there, and an import leads with its
    // status.
    let status = "all-host\nthrows = status";
    assert!(err(status, tag).contains("`throws = status` uses no tags"));
    assert!(err(status, read).contains("the layout is ()"));
    let take = "(import \"tw:err\" \"E\" (func (result i32 externref)))";
    assert_eq!(err(status, take), "");
    let exn = "(import \"tw:err\" \"get:\" (func (result externref)))";
    assert_eq!(err(status, exn), "");
    assert!(err("all-host\nthrows = js", exn).contains("only under `throws = status`"));
    assert!(err(status, &f("i32 externref")).contains("the layout is (i32, i32, externref)"));
    assert_eq!(err(status, &f("i32 i32 externref")), "");
    assert_eq!(err(&format!("{status}\nresults = single"), &f("i32")), "");
}

/// Under `results = single` the status is slot 0, so a member's own slot 0
/// spills: a GC reference there can't, and only that member is unsupported.
#[test]
fn status_single_gc_is_per_member() {
    let ir = text::parse("ir 1;\nclass C { f(): str; n(): u32; }").unwrap();
    let p = Profile::parse("all-gc\nresults = single\nthrows = status").unwrap();
    let gen = |module: &str| {
        let lang = wat::parse_str(format!(
            "(module (import \"tw:ret\" \"i32\" (func (result i32))) {module})"
        ))
        .unwrap();
        match ts_gen_bridge::generate(&ir, &p, &lang) {
            Ok(_) => String::new(),
            Err(e) => e.to_string(),
        }
    };
    let n = "(import \"tw:js/global\" \"C#n()\" (func (param externref) (result i32)))";
    assert_eq!(gen(n), "");
    let f = "(import \"tw:js/global\" \"C#f()\" (func (param externref) (result i32)))";
    let e = gen(f);
    assert!(e.contains("C#f()") && e.contains("can't spill"), "{e}");
}

#[test]
fn factory_keeps_its_own_fields() {
    let gen = |src: &str| {
        let ir = text::parse(src).unwrap();
        let p = Profile::parse("all-host").unwrap();
        let lang = wat::parse_str(passthrough(&ir, &[], &p, "")).unwrap();
        let opts = ts_gen_bridge::Options { factory: true };
        ts_gen_bridge::generate_opts(&ir, &[], &p, &lang, opts).map(|b| b.js)
    };
    for name in ["instantiate", "scratchUse", "tableLive"] {
        let e = gen(&format!("ir 1;\nexport {name}(): u32;\n")).unwrap_err();
        assert!(
            e.to_string()
                .contains(&format!("`{name}` is a bridge's own field")),
            "{e}"
        );
    }
    let js = gen("ir 1;\n@js(name = \"__proto__\")\nexport proto(): u32;\n").unwrap();
    assert!(js.contains("[\"__proto__\"]: "), "{js}");
    assert!(!js.contains(" __proto__: "), "{js}");
}

#[test]
fn mono_exports_dispatch_on_arguments() {
    let ir = text::parse(
        "ir 1;\nexport namespace u {\n  make<T in (u32, f64)>(): T;\n  id<T in (u32, str)>(x: T): T;\n}",
    )
    .unwrap();
    let err = |exports: &[(&str, &str)]| {
        let fs: Vec<String> = exports
            .iter()
            .map(|(k, ty)| format!("(func (export \"{k}\") {ty} unreachable)"))
            .collect();
        let lang = wat::parse_str(format!("(module {})", fs.join(" "))).unwrap();
        match ts_gen_bridge::generate(&ir, &Profile::all_host(), &lang) {
            Ok(_) => String::new(),
            Err(e) => e.to_string(),
        }
    };
    let id = ("u.id<u32>(T)", "(param i32) (result i32)");
    let make = |t: &'static str, ty: &'static str| (t, ty);
    assert_eq!(err(&[id, make("u.make<u32>()", "(result i32)")]), "");
    assert!(err(&[
        id,
        make("u.make<u32>()", "(result i32)"),
        make("u.make<f64>()", "(result f64)")
    ])
    .contains("can't be told apart by their arguments"));
    assert!(err(&[id, make("u.make<i64>()", "(result i64)")]).contains("isn't in the bound of `T`"));
}

#[test]
fn mono_variants_respect_concrete_bounds() {
    let ir = text::parse("ir 1;\nclass Bag<T in (u32, str)> { put(v: T); }").unwrap();
    let lang = |key: &str, ty: &str| {
        wat::parse_str(format!(
            "(module (import \"tw:js/global\" \"{key}\" (func (param externref {ty}))))"
        ))
        .unwrap()
    };
    let p = Profile::all_linear();
    let err = |key: &str, ty: &str| match ts_gen_bridge::generate(&ir, &p, &lang(key, ty)) {
        Ok(_) => String::new(),
        Err(e) => e.to_string(),
    };
    assert_eq!(err("Bag#put<u32>(T)", "i32"), "");
    assert!(err("Bag#put<f64>(T)", "f64").contains("`f64` isn't in the bound of `T`"));
    assert!(err("Bag#take<u32>(T)", "i32").contains("no generic IR member"));
}

#[test]
fn an_enum_of_a_module_resolves() {
    let ir = text::parse(
        "ir 1;\nf() throws \"m\".E;\nmodule \"m\" { enum E extends err { @js(instance = TypeError) T(Str); } }",
    )
    .unwrap();
    let p = Profile::all_host();
    let lang = wat::parse_str(passthrough(&ir, &[], &p, "")).unwrap();
    ts_gen_bridge::generate(&ir, &p, &lang).unwrap();
}

/// A type export has no JS value (§5): the bridge of a list that names the
/// module's types is the bridge of the list without them, wherever they
/// stand in it, and reads none of their names off the module.
#[test]
fn a_type_export_is_nothing_to_fetch() {
    let p = Profile::all_host();
    let bridge = |exports: &str| {
        let src = format!(
            r#"ir 1;
module "m" {{
  interface _Foo {{ get a(): f64; @js(object) new(); }}
  interface Secret {{ touch(); }}
  enum Mode {{ @js("a") A; @js("b") B; }}
  type Alias = _Foo;
  struct Size {{ w: f64; h: f64; }}
  namespace Types {{ interface Inner {{ get b(): f64; }} }}
  class K {{ new(); static make(): K; is(k: K): bool; }}
  make(s: Secret, m: Mode, a: Alias, i: Types.Inner, z: Size): _Foo;
  export {{ {exports} }};
}}
"#
        );
        let ir = text::parse(&src).unwrap();
        ts_gen_abi::validate::validate(&ir).unwrap_or_else(|e| panic!("{}", e[0]));
        let lang = wat::parse_str(passthrough(&ir, &[], &p, "")).unwrap();
        ts_gen_bridge::generate(&ir, &p, &lang).unwrap_or_else(|e| panic!("{e}"))
    };
    let values = bridge("K, make");
    let types = "_Foo as Foo, _Foo as Bar, _Foo as default, Mode, Alias, Size, Types";
    for list in [format!("K, make, {types}"), format!("{types}, K, make")] {
        let listed = bridge(&list);
        assert_eq!(listed.js, values.js);
        assert_eq!(listed.wat, values.wat);
    }
    // What the bridge reads off the module's namespace, `$m0`.
    let read: Vec<&str> = values.js.split("$m0").skip(1).collect();
    let reads = |name: &str| {
        let names = [format!(".{name}"), format!("[\"{name}\"]")];
        read.iter()
            .any(|r| names.iter().any(|n| r.starts_with(n.as_str())))
    };
    assert!(reads("K") && reads("make"), "{}", values.js);
    for name in ["Foo", "Bar", "default", "Mode", "Alias", "Size", "Types"] {
        assert!(!reads(name), "{name}");
    }
}

/// A constant is no call (§6): the bridge of an IR with constants is the
/// bridge of the IR without them, wherever they are declared, and an IR of
/// constants alone has the bridge of an empty one.
#[test]
fn a_constant_is_nothing_to_bridge() {
    let p = Profile::all_host();
    let bridge = |src: &str| {
        let ir = text::parse(src).unwrap_or_else(|e| panic!("{e}"));
        ts_gen_abi::validate::validate(&ir).unwrap_or_else(|e| panic!("{}", e[0]));
        let lang = wat::parse_str(passthrough(&ir, &[], &p, "")).unwrap();
        ts_gen_bridge::generate(&ir, &p, &lang).unwrap_or_else(|e| panic!("{e}"))
    };
    let with = r#"ir 1;
class Node {
  static const ELEMENT_NODE: u16 = 1;
  new();
  static const TIMEOUT_IGNORED: f64 = -1;
  static make(): Node;
  get nodeType(): u16;
}
interface Flags {
  static const NONE: u32 = 0;
  get bits(): u32;
}
enum NodeFilter {
  @js("accept") Accept;
  static const FILTER_ACCEPT: f64 = 1;
  static of(n: Node): NodeFilter;
}
namespace GPUBufferUsage {
  const MAP_READ: u32 = 1;
  usage(f: Flags): u32;
  namespace Deep {
    const HALF: f32 = 0.5;
  }
}
const VERSION: i53 = 9007199254740991;
version(): f64;
module "m" {
  const LEVEL: f64 = 0.5;
  level(): f64;
  export { LEVEL, level };
}
"#;
    let constant = |l: &&str| {
        let l = l.trim_start();
        l.starts_with("const ") || l.starts_with("static const ")
    };
    let without: Vec<&str> = with.lines().filter(|l| !constant(l)).collect();
    let without = without.join("\n").replace("LEVEL, ", "");
    assert!(!without.contains("const") && !without.contains("LEVEL"));
    let (with, without) = (bridge(with), bridge(&without));
    assert_eq!(with.js, without.js);
    assert_eq!(with.wat, without.wat);
    for name in ["ELEMENT_NODE", "NONE", "FILTER_ACCEPT", "MAP_READ", "HALF"] {
        assert!(
            !with.js.contains(name) && !with.wat.contains(name),
            "{name}"
        );
    }
    assert!(!with.js.contains("VERSION") && !with.js.contains("LEVEL"));

    let only = r#"ir 1;
class Node { static const ELEMENT_NODE: u16 = 1; }
enum NodeFilter { @js("accept") Accept; static const FILTER_ACCEPT: f64 = 1; }
namespace GPUBufferUsage { const MAP_READ: u32 = 1; }
const VERSION: f64 = 3;
module "m" { const LEVEL: f64 = 0.5; export { LEVEL }; }
"#;
    let (only, empty) = (bridge(only), bridge("ir 1;\n"));
    assert_eq!(only.js, empty.js);
    assert_eq!(only.wat, empty.wat);
}

/// A lib's member is laid out against the lib's own declarations (§5):
/// an IR that declares `class Kind` leaves std's `Date#kind()` its
/// `enum Kind`, and the bridge it has without the class.
#[test]
fn a_libs_member_keeps_the_libs_declarations() {
    let lib = text::parse(
        "ir 1;\nlib std;\n\nenum Kind { @js(\"a\") A; @js(\"b\") B; }\nclass Date { kind(): Kind; }\n",
    )
    .unwrap();
    let libs = [lib];
    let lang = |result: &str| {
        wat::parse_str(format!(
            "(module (import \"tw:js/global\" \"Date#kind()\" (func (param externref) (result {result}))))"
        ))
        .unwrap()
    };
    let p = Profile::all_linear();
    let bridge = |ir: &str, result: &str| {
        let ir = text::parse(ir).unwrap();
        ts_gen_bridge::generate_with(&ir, &libs, &p, &lang(result)).map_err(|e| e.to_string())
    };
    let plain = bridge("ir 1;\nwith std;\n", "i32").unwrap_or_else(|e| panic!("{e}"));
    let shadowed =
        bridge("ir 1;\nwith std;\n\nclass Kind {}\n", "i32").unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(shadowed.js, plain.js);
    assert_eq!(shadowed.wat, plain.wat);
    let e = bridge("ir 1;\nwith std;\n\nclass Kind {}\n", "externref")
        .err()
        .unwrap();
    assert!(
        e.contains("the language declares (externref), the layout is (i32)"),
        "{e}"
    );
}

#[test]
fn mono_keys_name_a_property() {
    let ir = text::parse(
        "ir 1;\ninterface Sizes { get width(): u32; get \"a(b\"(): u32; get \"a>b,c\"(): u32; }\nclass Shape { static read<K in keyof Sizes>(key: K): Sizes[K] = u32; }",
    )
    .unwrap();
    let lang = |key: &str| {
        let key = key.replace('"', "\\\"");
        wat::parse_str(format!(
            "(module (import \"tw:js/global\" \"{key}\" (func (result i32))))"
        ))
        .unwrap()
    };
    let p = Profile::all_linear();
    let err = |key: &str| match ts_gen_bridge::generate(&ir, &p, &lang(key)) {
        Ok(_) => String::new(),
        Err(e) => e.to_string(),
    };
    assert_eq!(err(r#"Shape.read<"width">(K)"#), "");
    // A quoted name holds any character.
    assert_eq!(err(r#"Shape.read<"a(b">(K)"#), "");
    assert_eq!(err(r#"Shape.read<"a>b,c">(K)"#), "");
    assert!(err(r#"Shape.read<"height">(K)"#).contains(r#"`"height"` isn't a key of `Sizes`"#));
    assert!(err("Shape.read<u32>(K)").contains("`u32` isn't a key of `Sizes`"));
}

/// The value at `path` of the lowered JSON (`members[0].sig.core`).
fn json_at<'j>(j: &'j Json, path: &str) -> &'j Json {
    let mut j = j;
    for seg in path.split('.') {
        let (key, index) = match seg.split_once('[') {
            Some((key, i)) => (key, i.trim_end_matches(']').parse::<usize>().ok()),
            None => (seg, None),
        };
        j = match j {
            Json::Obj(fs) => fs.iter().find(|(k, _)| k == key).map(|(_, v)| v),
            _ => None,
        }
        .unwrap_or_else(|| panic!("no `{key}` of `{path}`"));
        if let (Some(i), Json::Arr(xs)) = (index, j) {
            j = &xs[i];
        }
    }
    j
}

/// A lowered core type's `params` and `results`, in WAT.
fn json_sig(j: &Json) -> String {
    let list = |key: &str, what: &str| match json_at(j, key) {
        Json::Arr(vs) if !vs.is_empty() => {
            let vs: Vec<&str> = vs
                .iter()
                .map(|v| match v {
                    Json::Str(s) => s.as_str(),
                    _ => panic!("{key}: not a value type"),
                })
                .collect();
            format!(" ({what} {})", vs.join(" "))
        }
        _ => String::new(),
    };
    list("params", "param") + &list("results", "result")
}

fn json_str<'j>(j: &'j Json, path: &str) -> &'j str {
    match json_at(j, path) {
        Json::Str(s) => s,
        _ => panic!("`{path}` isn't a string"),
    }
}

/// A language module that takes every name from the lowered JSON links
/// under a profile that renames them (§12, §19): a member's module, a
/// function type's `call`, `box` and `trampoline`. The same module by the
/// defaults doesn't.
#[test]
fn the_lowered_json_names_what_the_bridge_takes() {
    let ir = text::parse("ir 1;\n\nf(cb: fn(u8));\n\ng(): fn(u8);\n").unwrap();
    let renames = "rename.tw:js/global = env, rename.tw:box = my:box, rename.tw:call = my:call, \
                   rename.tw:call:fn(u8) = cb_u8, rename.tw:drop:fn(u8) = drop_u8";
    let module = |p: &Profile| {
        let j = json::lower(&ir, p);
        let import = |at: &str, sig: &str| {
            format!(
                "  (import {} {} (func{}))\n",
                wat_str(json_str(&j, &format!("{at}.module"))),
                wat_str(json_str(&j, &format!("{at}.name"))),
                json_sig(json_at(&j, sig))
            )
        };
        let mut m = String::from("(module\n");
        for i in 0..2 {
            let at = format!("members[{i}]");
            m += &format!(
                "  (import {} {} (func{}))\n",
                wat_str(json_str(&j, &format!("{at}.module"))),
                wat_str(json_str(&j, &format!("{at}.symbol"))),
                json_sig(json_at(&j, &format!("{at}.sig.core")))
            );
        }
        let cb = "members[0].sig.params[0].repr";
        m += &import(&format!("{cb}.box.import"), &format!("{cb}.box"));
        let call = "members[1].sig.results[0].repr";
        m += &import(&format!("{call}.call"), &format!("{call}.op.core"));
        m += "  (memory (export \"memory\") 1)\n";
        m += &format!(
            "  (func (export {}){} unreachable)\n",
            wat_str(json_str(&j, &format!("{cb}.trampoline"))),
            json_sig(json_at(&j, &format!("{cb}.op.core")))
        );
        // The JSON gives `tw:drop:F` as its parts: the function type.
        let drop = protocol::drop_export(json_str(&j, &format!("{cb}.fn")));
        m += &format!(
            "  (func (export {}) (param i32) unreachable))\n",
            wat_str(&p.export(&drop))
        );
        m
    };
    let renamed = Profile::parse(&format!("all-linear, {renames}")).unwrap();
    let written = module(&renamed);
    for name in [
        "\"env\" \"f(fn(u8))\"",
        "\"my:box\"",
        "\"my:call\"",
        "\"cb_u8\"",
    ] {
        assert!(written.contains(name), "{name}:\n{written}");
    }
    let lang = wat::parse_str(&written).unwrap_or_else(|e| panic!("{e}\n{written}"));
    if let Err(e) = ts_gen_bridge::generate(&ir, &renamed, &lang) {
        panic!("{e}\n{written}");
    }
    let defaults = wat::parse_str(module(&Profile::all_linear())).unwrap();
    ts_gen_bridge::generate(&ir, &Profile::all_linear(), &defaults).unwrap();
    let e = ts_gen_bridge::generate(&ir, &renamed, &defaults)
        .err()
        .unwrap()
        .to_string();
    assert!(e.contains("no IR member or protocol operation"), "{e}");
    // Under `mangle` (§19) an import is the symbol of the renamed group,
    // and a renamed export is as written.
    let mangled = Profile::parse(&format!("all-linear, {renames}, mangle = host")).unwrap();
    let written = module(&mangled);
    for name in [
        "\"host\" \"twi__env__f_28fn_28u8_29_29\"",
        "\"host\" \"twi__my_3abox__fn_28u8_29\"",
        "\"host\" \"twi__my_3acall__fn_28u8_29\"",
        "(export \"cb_u8\")",
        "(export \"drop_u8\")",
    ] {
        assert!(written.contains(name), "{name}:\n{written}");
    }
    let lang = wat::parse_str(&written).unwrap_or_else(|e| panic!("{e}\n{written}"));
    if let Err(e) = ts_gen_bridge::generate(&ir, &mangled, &lang) {
        panic!("{e}\n{written}");
    }
    // A key is an export's whole name, renamed as any is.
    let ir = text::parse("ir 1;\n\nexport namespace app { g(v: u32): u32; }\n").unwrap();
    for profile in [
        "rename.app.g(u32) = app_g",
        "rename.app.g(u32) = app_g, mangle = env",
    ] {
        let p = Profile::parse(profile).unwrap();
        assert_eq!(
            json_str(&json::lower(&ir, &p), "members[0].symbol"),
            "app_g"
        );
        let lang = |name: &str| {
            let f = format!(
                "(module (func (export {}) (param i32) (result i32) local.get 0))",
                wat_str(name)
            );
            ts_gen_bridge::generate(&ir, &p, &wat::parse_str(f).unwrap())
        };
        lang("app_g").unwrap();
        let e = lang(&Profile::parse("mangle = env").unwrap().export("app.g(u32)"));
        assert!(
            e.err()
                .unwrap()
                .to_string()
                .contains("it must export `app_g`"),
            "{profile}"
        );
    }
}

/// A generator in another language restates the rule (§19): the spec's
/// JS gives the symbols the code does, of every name the lowered JSON has
/// for `@cloudflare/workers-types` and of names of every kind of byte.
#[test]
fn the_specs_js_mangles_as_the_code_does() {
    let Some(node) = node() else {
        if std::env::var("CI").is_ok() {
            panic!("Node 26+ is required under CI");
        }
        eprintln!("skipping the spec's JS: no Node 26+");
        return;
    };
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
    let spec = std::fs::read_to_string(root.join("IR.md")).unwrap();
    let section = spec.split("### Mangled names").nth(1).unwrap();
    let js = section.split("```js").nth(1).unwrap();
    let js = js.split("```").next().unwrap();

    fn names(j: &Json, out: &mut Vec<Vec<String>>) {
        match j {
            Json::Obj(fs) => {
                let str_ = |key: &str| match fs.iter().find(|(k, _)| k == key) {
                    Some((_, Json::Str(s))) => Some(s.clone()),
                    _ => None,
                };
                if let Some(name) = str_("key").or(str_("name")) {
                    out.push(str_("module").into_iter().chain([name]).collect());
                }
                fs.iter().for_each(|(_, v)| names(v, out));
            }
            Json::Arr(a) => a.iter().for_each(|v| names(v, out)),
            _ => {}
        }
    }
    let src = std::fs::read_to_string(root.join("tests/fixtures/workers-types.tw")).unwrap();
    let ir = text::parse(&src).unwrap();
    let mut all = Vec::new();
    names(&json::lower(&ir, &Profile::all_host()), &mut all);
    assert!(all.len() > 5000, "{}", all.len());
    for name in [
        "",
        "_",
        "__",
        "a__b",
        "_5f",
        "%41",
        "a b",
        "é",
        "日本",
        "𝒳",
        "\0\n\u{7f}",
    ] {
        all.push(vec![name.into()]);
        all.push(vec![name.into(), name.into()]);
    }
    let want: Vec<String> = all
        .iter()
        .map(|n| match &n[..] {
            [module, name] => ts_gen_abi::mangle::import(module, name),
            [name] => ts_gen_abi::mangle::export(name),
            _ => unreachable!(),
        })
        .collect();

    let out = Path::new(env!("CARGO_TARGET_TMPDIR")).join("mangle-js");
    std::fs::create_dir_all(&out).unwrap();
    let strs = |n: &Vec<String>| Json::Arr(n.iter().cloned().map(Json::Str).collect());
    let input = Json::Arr(all.iter().map(strs).collect());
    std::fs::write(out.join("names.json"), input.pretty()).unwrap();
    let script = format!(
        "import fs from \"node:fs\";\nimport assert from \"node:assert\";\n{js}\n\
         for (const n of JSON.parse(fs.readFileSync(\"names.json\", \"utf8\"))) {{\n\
           const s = mangle(...n);\n  assert.deepEqual(demangle(s), n);\n  console.log(s);\n}}\n"
    );
    std::fs::write(out.join("mangle.mjs"), script).unwrap();
    let run = Command::new(&node)
        .arg("mangle.mjs")
        .current_dir(&out)
        .output()
        .unwrap();
    let stderr = String::from_utf8_lossy(&run.stderr);
    assert!(run.status.success(), "{stderr}");
    let got = String::from_utf8(run.stdout).unwrap();
    let got: Vec<&str> = got.lines().collect();
    assert_eq!(got.len(), want.len());
    for ((got, want), name) in got.iter().zip(&want).zip(&all) {
        assert_eq!(got, want, "{name:?}");
    }
}

/// Benchmarks (`just bench`, `BENCH=<name>` to pick one): each
/// `benches/<name>/` has an `ir.ts`, a `profiles` file of `<name>: <profile>`
/// lines, an optional `protocol` (plus `protocol.<profile name>` additions),
/// and a `bench.mjs` run once per profile. The language is the pass-through
/// module with `loops`, over `benches/runtime.wat` (a bump allocator whose
/// `free` is free, so the allocator isn't measured).
#[test]
#[ignore]
fn bench() {
    let node = node().expect("Node 26+");
    let benches = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("benches");
    let only = std::env::var("BENCH").ok();
    let mut dirs: Vec<PathBuf> = std::fs::read_dir(&benches)
        .unwrap()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.join("ir.ts").exists())
        .collect();
    dirs.sort();
    let bench_runtime = std::fs::read_to_string(benches.join("runtime.wat")).unwrap();
    let results = Path::new(env!("CARGO_TARGET_TMPDIR")).join("bench/results.jsonl");
    std::fs::create_dir_all(results.parent().unwrap()).unwrap();
    let _ = std::fs::remove_file(&results);
    for dir in dirs {
        let name = dir.file_name().unwrap().to_string_lossy().to_string();
        if only.as_deref().is_some_and(|o| o != name) {
            continue;
        }
        let read = |f: &str| std::fs::read_to_string(dir.join(f)).ok();
        let ir = text::parse(&read("ir.ts").unwrap()).unwrap_or_else(|e| panic!("ir.ts: {e}"));
        let libs: Vec<Ir> = read("lib.ts")
            .map(|l| text::parse(&l).unwrap_or_else(|e| panic!("lib.ts: {e}")))
            .into_iter()
            .collect();
        for line in read("profiles")
            .unwrap()
            .lines()
            .filter(|l| !l.trim().is_empty())
        {
            let (pname, ptext) = line.split_once(':').expect("`name: profile`");
            let pname = pname.trim();
            let profile = Profile::parse(ptext).unwrap_or_else(|e| panic!("{pname}: {e}"));
            let protocol = format!(
                "{}\n{}\nloops\n",
                read("protocol").unwrap_or_default(),
                read(&format!("protocol.{pname}")).unwrap_or_default()
            );
            RUNTIME.with(|r| *r.borrow_mut() = Some(bench_runtime.clone()));
            let lang_src = passthrough(&ir, &libs, &profile, &protocol);
            let lang = wat::parse_str(&lang_src).unwrap_or_else(|e| panic!("{name}/{pname}: {e}"));
            let bridge = ts_gen_bridge::generate_with(&ir, &libs, &profile, &lang)
                .unwrap_or_else(|e| panic!("{name}/{pname}: {e}"));
            let out = Path::new(env!("CARGO_TARGET_TMPDIR"))
                .join("bench")
                .join(&name)
                .join(pname);
            let _ = std::fs::remove_dir_all(&out);
            std::fs::create_dir_all(&out).unwrap();
            std::fs::copy(dir.join("bench.mjs"), out.join("bench.mjs")).unwrap();
            std::fs::copy(benches.join("lib.mjs"), out.join("lib.mjs")).unwrap();
            std::fs::write(out.join("bridge.js"), &bridge.js).unwrap();
            std::fs::write(out.join("bridge.wasm"), &bridge.wasm).unwrap();
            std::fs::write(out.join("lang.wasm"), &lang).unwrap();
            if let Some(b) = read("baseline.wat") {
                let b = wat::parse_str(&b).unwrap_or_else(|e| panic!("baseline.wat: {e}"));
                std::fs::write(out.join("baseline.wasm"), b).unwrap();
            }
            let run = Command::new(&node)
                .arg("--expose-gc")
                .arg("bench.mjs")
                .env("BENCH_PROFILE", pname)
                .env("BENCH_NAME", &name)
                .env("BENCH_OUT", &results)
                .current_dir(&out)
                .output()
                .unwrap();
            print!("{}", String::from_utf8_lossy(&run.stdout));
            if !run.status.success() {
                panic!(
                    "{name}/{pname}: bench.mjs failed\n{}",
                    String::from_utf8_lossy(&run.stderr)
                );
            }
        }
    }
    println!("results: {}", results.display());
}
