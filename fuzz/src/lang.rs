//! A language module for an IR, written from its layouts: the bridge
//! generator's third input.
//!
//! It passes values through. Each import is re-exported as `call:<key>`,
//! the variants its parameters of an enum and of a `buffer` derive (§7) beside
//! it, and each export forwards to `("test:impl", key)`, so JS on both
//! sides sees what crosses. The exports are the IR's own and those the bridge
//! asks for by name: a callback's trampoline, a handle's drop.
//!
//! Under `mangle` (§19) what the bridge provides and what it reads are
//! symbols. `test:impl` is the embedder's and a `call:<key>` or a `test:`
//! export the module's own, each under its name.

use std::fmt::Write;

use ts_gen_abi::ir::{Bound, FnType, Ir, Literal, Path, Type, TypeRef};
use ts_gen_abi::key::{Keyed, Keys, Role};
use ts_gen_abi::keyed::{self, Map};
use ts_gen_abi::layout::{self, spill_name, Def, FuncType, Heap, Layouts, Storage, ValType};
use ts_gen_abi::profile::{MemoryWidth, Profile, Refs, Results, Throws};
use ts_gen_abi::resolve::Context;
use ts_gen_abi::{protocol, text, union};

use crate::gen::data;

/// The allocator and table the bridge's own tests count with.
const RUNTIME: &str = include_str!("../../bridge/tests/runtime.wat");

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
            Heap::Extern => "extern".to_string(),
            Heap::Any => "any".to_string(),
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
        match r.nullable {
            true => format!("(ref null {heap})"),
            false => format!("(ref {heap})"),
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
        for (what, vs) in [("param", &f.params), ("result", &f.results)] {
            if !vs.is_empty() {
                let vs: Vec<String> = vs.iter().map(|v| self.ty(v)).collect();
                let _ = write!(s, " ({what} {})", vs.join(" "));
            }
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

fn is_ref(v: &ValType) -> bool {
    matches!(v, ValType::Ref(r) if r.heap == Heap::Extern)
}

/// A value of bridge type `v` at `at`; a reference out of the language's
/// slot under `refs = index`.
fn take(index: bool, v: &ValType, at: &str) -> String {
    match v {
        ValType::Ref(r) if index && r.heap == Heap::Extern && !r.nullable => {
            format!(" (ref.as_non_null (call $ltake {at}))")
        }
        ValType::Ref(r) if index && r.heap == Heap::Extern => format!(" (call $ltake {at})"),
        _ => format!(" {at}"),
    }
}

/// The derived variants of `k` (§7) a language can import: one for each
/// arm a parameter of an enum takes in the enum's place, and those of a
/// `buffer`, which name `ArrayBuffer` and `ArrayBufferView`, where the IR
/// or a lib declares them.
pub fn variants(keys: &Keys<'_>, k: &Keyed<'_>) -> Vec<(String, Vec<Type>)> {
    let declared = |name: &str| {
        let path = Path::rooted([name]);
        keys.symbols.resolve(&path, &Context::default()).is_some()
    };
    let missing: Vec<Type> = union::BUFFER_HANDLES
        .iter()
        .filter(|n| !declared(n))
        .map(|n| {
            Type::Named(TypeRef {
                path: Path::rooted([*n]),
                args: Vec::new(),
            })
        })
        .collect();
    let mut all = union::variants(keys, k);
    all.retain(|(_, tys)| {
        let mut named = false;
        for t in tys {
            t.walk(&mut |t| named |= missing.contains(t));
        }
        !named
    });
    all
}

/// The mono variants of `k` over its keys (§13): a member of a class with
/// no type parameters whose own are each a key of a closed map, at each
/// property of the first's map. A key is the member's with the type
/// arguments after its name (§6).
pub fn keyed_variants(keys: &Keys<'_>, k: &Keyed<'_>) -> Vec<(String, Vec<Type>)> {
    let m = k.member;
    let maps: Option<Vec<Vec<String>>> = m
        .tparams
        .iter()
        .map(|p| match &p.bound {
            Some(Bound::KeyOf(map)) => match keyed::map(&keys.symbols, map, &k.cx)? {
                Map::Closed(props) => Some(props.into_iter().map(|p| p.0).collect()),
                Map::Open(_) => None,
            },
            _ => None,
        })
        .collect();
    let generic = k.class().is_some_and(|c| !c.tparams.is_empty());
    let Some(maps) = maps.filter(|maps| !maps.is_empty() && !generic) else {
        return Vec::new();
    };
    let params = keys.params(m, m.params.iter().map(|p| &p.ty), &k.cx);
    let Some(head) = k.key.strip_suffix(&params) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for at in 0..maps[0].len() {
        // The keys after the first's take their maps' in step.
        let targs: Option<Vec<Type>> = maps
            .iter()
            .map(|props| {
                Some(Type::Lit(Literal::Str(
                    props.get(at % props.len().max(1))?.clone(),
                )))
            })
            .collect();
        let Some(targs) = targs else { continue };
        let spelled: Vec<String> = targs
            .iter()
            .map(|t| keys.ty(t, &Context::default()))
            .collect();
        let key = format!("{head}<{}>{params}", spelled.join(","));
        out.push((key, targs));
    }
    out
}

/// Each function type `t` holds, behind an alias too, with its spelling
/// in `cx`.
fn functions(
    keys: &Keys<'_>,
    t: &Type,
    cx: &Context<'_>,
    depth: u32,
    out: &mut Vec<(String, FnType)>,
) {
    t.walk(&mut |t| match t {
        Type::Fn(f) => out.push((keys.ty(t, cx), (**f).clone())),
        Type::Named(r) if depth > 0 => {
            if let Some((_, unfolded)) = keys.symbols.unfold(r, cx) {
                functions(keys, &unfolded, cx, depth - 1, out);
            }
        }
        _ => {}
    });
}

/// `(import "module" "name"`, of what the bridge provides, as `profile`
/// has the language declare it. Both are the profile's names already.
fn imported(profile: &Profile, module: &str, name: &str) -> String {
    let i = profile.import(module, name);
    format!("(import {} {}", wat_str(&i.module), wat_str(&i.name))
}

/// The runtime under the profile's names (§12, §19): the exports the bridge
/// reads, its memory, which is never a symbol, and its imports of the table.
fn renamed(mut runtime: String, profile: &Profile) -> String {
    let export = |name: &str| format!("(export {})", wat_str(name));
    let memory = profile.name(protocol::MEMORY);
    runtime = runtime.replace(&export(protocol::MEMORY), &export(memory));
    for name in [protocol::REALLOC, protocol::FREE, protocol::TERMINATED] {
        let to = profile.export(profile.name(name));
        runtime = runtime.replace(&export(name), &export(&to));
    }
    let table = format!("(import {} \"", wat_str(protocol::TABLE));
    let mut parts = runtime.split(&table);
    let mut out = parts.next().unwrap_or_default().to_string();
    for part in parts {
        let (name, rest) = part.split_once('"').expect("an import's name");
        out.push_str(&imported(profile, protocol::TABLE, name));
        out.push_str(rest);
    }
    out
}

/// The pass-through language module of `ir` under `profile`, as WAT,
/// exporting `asked` too, with a keyed member as its mono variants when
/// `mono`. A protocol name is the profile's (§12). An error is a layout
/// that can't be computed.
pub fn passthrough(
    ir: &Ir,
    profile: &Profile,
    asked: &[String],
    mono: bool,
) -> layout::Result<String> {
    let l = Layouts::new(ir, profile);
    let keys = Keys::new(ir);
    let mut types = Types::default();
    let (mut imports, mut funcs) = (String::new(), String::new());
    let index = profile.refs == Refs::Index;
    if profile.results == Results::Single {
        let ret = profile.name(protocol::RET);
        for vt in protocol::SPILL_TYPES {
            if index && vt == "externref" {
                continue;
            }
            let _ = writeln!(
                imports,
                "  {} (func $ret_{vt} (result {vt})))\n  {} (func $push_{vt} (param {vt})))",
                imported(profile, ret, vt),
                imported(profile, ret, &format!("{}{vt}", protocol::RET_PUSH))
            );
        }
    }
    let mut n = 0;
    let mut import = |module: &str, key: &str, f: &FuncType| -> layout::Result<()> {
        let lc = l.lang_core(f)?;
        let (isig, sig) = (types.sig(&l.lang_ty(&lc.ty)), types.sig(f));
        let _ = writeln!(
            imports,
            "  {} (func $i{n}{isig}))",
            imported(profile, profile.module(module), key)
        );
        // Under `refs = index` (§13) a reference argument goes in a slot for
        // the call, freed on the way out, and a reference result comes out
        // of the language's slot.
        let (mut locals, mut body, mut frees) = (String::new(), String::new(), String::new());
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
                let _ = write!(locals, " (local $r{j} {})", types.ty(&l.lang_val(v)));
            }
            for j in (0..lc.ty.results.len()).rev() {
                let _ = write!(body, " (local.set $r{j})");
            }
            for (j, v) in lc.ty.results.iter().enumerate() {
                body.push_str(&take(index, v, &format!("(local.get $r{j})")));
            }
        }
        // The spilled slots are popped after slot 0, so the forwarder keeps
        // the full signature.
        for v in &lc.spill {
            if index && is_ref(v) {
                body.push_str(&take(index, v, "(call $ret_i32)"));
                continue;
            }
            let _ = write!(body, " (call $ret_{})", spill_name(v).unwrap());
            if matches!(v, ValType::Ref(r) if !r.nullable) {
                body.push_str(" ref.as_non_null");
            }
        }
        if !frees.is_empty() {
            let rs: Vec<String> = f.results.iter().map(|v| types.ty(v)).collect();
            let rs = match rs.is_empty() {
                true => String::new(),
                false => format!(" (result {})", rs.join(" ")),
            };
            locals.push_str(" (local $e exnref)");
            body = format!(
                " (block $done{rs} (local.set $e (block $h (result exnref) (try_table{rs} (catch_all_ref $h){body}) (br $done))){frees} (throw_ref (local.get $e))){frees}"
            );
        }
        let _ = writeln!(
            funcs,
            "  (func (export {}){sig}{locals}{body})",
            wat_str(&format!("call:{key}"))
        );
        n += 1;
        Ok(())
    };
    let members = keys.members();
    for k in &members {
        let Role::Import(module) = &k.role else {
            continue;
        };
        // Under `throws = status` the forwarder returns the status too.
        import(module, &k.key, &l.status(&l.member(k, &[])?.core()))?;
        for (key, tys) in variants(&keys, k) {
            let f = l.member_as(k, &[], Some(&tys))?.core();
            import(module, &key, &l.status(&f))?;
        }
        if mono {
            for (key, targs) in keyed_variants(&keys, k) {
                import(module, &key, &l.status(&l.member(k, &targs)?.core()))?;
            }
        }
    }
    // A callback type is named by its canonical spelling as the member
    // erases it (§13), which keeps a type parameter's name: its layout is
    // read where the member is.
    let mut callbacks: Vec<(String, FnType, &Context)> = Vec::new();
    for k in &members {
        let m = k.member;
        for t in m.params.iter().map(|p| &p.ty).chain([&m.result]) {
            let mut found = Vec::new();
            functions(
                &keys,
                &keyed::erased(&keys.symbols, t, &k.cx),
                &k.cx,
                4,
                &mut found,
            );
            callbacks.extend(found.into_iter().map(|(name, f)| (name, f, &k.cx)));
        }
    }
    let mut exports: Vec<(String, FuncType)> = Vec::new();
    for k in members.iter().filter(|k| k.role == Role::Export) {
        let variants = match mono {
            true => keyed_variants(&keys, k),
            false => Vec::new(),
        };
        if variants.is_empty() {
            exports.push((k.key.clone(), l.member(k, &[])?.core()));
        }
        for (key, targs) in variants {
            exports.push((key, l.member(k, &targs)?.core()));
        }
    }
    for asked in asked {
        // The bridge asks by the profile's name, for what the default
        // names.
        let renamed = profile.renames.iter().find(|(_, to)| *to == asked);
        let name = renamed.map_or(asked, |(from, _)| from);
        let f = if let Some(f) = l.fixed_op(None, name) {
            f
        } else if let Some(spelling) = name.strip_prefix("tw:call:") {
            match callbacks.iter().find(|(s, ..)| s == spelling) {
                Some((_, f, cx)) => l.trampoline(f, cx)?.core(),
                None => match text::parse_type(spelling) {
                    Ok(Type::Fn(f)) => l.trampoline(&f, &Context::default())?.core(),
                    _ => {
                        return Err(layout::Error::Invalid(format!(
                            "`{spelling}` doesn't read back as a function type"
                        )))
                    }
                },
            }
        } else {
            l.handle_op()?
        };
        exports.push((asked.clone(), f));
    }
    for (x, (key, f)) in exports.iter().enumerate() {
        let lc = l.lang_core(f)?;
        let (sig, esig) = (types.sig(f), types.sig(&l.lang_ty(&lc.ty)));
        let _ = writeln!(
            imports,
            "  (import \"test:impl\" {} (func $x{x}{sig}))",
            wat_str(key)
        );
        // Under `refs = index` the arguments' slots are the language's, and
        // the results' the bridge's (§13).
        let mut body = String::new();
        for (i, v) in f.params.iter().enumerate() {
            match index && is_ref(v) {
                true => body.push_str(&take(index, v, &format!("(local.get {i})"))),
                false => {
                    let _ = write!(body, " (local.get {i})");
                }
            }
        }
        let _ = write!(body, " (call $x{x})");
        let put = |j: usize, v: &ValType| match index && is_ref(v) {
            true => format!("(call $lput (local.get $r{j}))"),
            false => format!("(local.get $r{j})"),
        };
        if !lc.spill.is_empty() || index {
            let mut locals = String::new();
            for (j, v) in f.results.iter().enumerate() {
                let _ = write!(locals, " (local $r{j} {})", types.ty(v));
            }
            for j in (0..f.results.len()).rev() {
                let _ = write!(body, " (local.set $r{j})");
            }
            let direct = lc.ty.results.len();
            for (j, v) in lc.spill.iter().enumerate() {
                let vt = match index && is_ref(v) {
                    true => "i32",
                    false => spill_name(v).unwrap(),
                };
                let _ = write!(body, " (call $push_{vt} {})", put(j + direct, v));
            }
            for (j, v) in f.results.iter().enumerate().take(direct) {
                let _ = write!(body, " {}", put(j, v));
            }
            body = format!("{locals}{body}");
        }
        let _ = writeln!(
            funcs,
            "  (func (export {}){esig}{body})",
            wat_str(&profile.export(key))
        );
    }
    let (p, mem) = match profile.memory {
        Some(MemoryWidth::M64) => ("i64", "i64"),
        _ => ("i32", ""),
    };
    let mut runtime = RUNTIME.replace("{P}", p).replace("{MEM}", mem);
    if profile.termination_flag {
        // With a memory, the address of a state byte below the allocator's
        // first block; without one, the state itself.
        let g = match profile.memory {
            Some(_) => format!("{p} ({p}.const 8)"),
            None => "(mut i32) (i32.const 0)".into(),
        };
        let _ = writeln!(
            runtime,
            "  (global (export {}) {g})",
            wat_str(protocol::TERMINATED)
        );
    }
    let runtime = renamed(runtime, profile);
    let decls = types.decls();
    Ok(format!("(module\n{decls}{imports}{runtime}{funcs})\n"))
}

/// The echo language module of a [`crate::gen::data`] IR: `echo` lends its
/// argument to `observe` and returns it, and `make` returns what `produce`
/// gives. Where those are element access (§6), each takes the index
/// first, and `make` has `forget` delete the element it read. `None` when
/// the type's wire differs by direction, so that a value can't be
/// forwarded as it is.
pub fn echo(ir: &Ir, profile: &Profile) -> layout::Result<Option<String>> {
    let l = Layouts::new(ir, profile);
    let keys = Keys::new(ir);
    let members = keys.members();
    let named = |name: &str| {
        let k = members.iter().find(|k| k.member.kind.name() == Some(name));
        k.expect("an echo IR's member")
    };
    let [observe, produce, echo, make] = ["observe", "produce", "echo", "make"].map(named);
    let forget = members
        .iter()
        .find(|k| k.member.kind.name() == Some("forget"));
    let core = |k: &Keyed<'_>| l.member(k, &[]).map(|s| s.core());
    let (o, p, e, m) = (core(observe)?, core(produce)?, core(echo)?, core(make)?);
    // The index of an element: a `u32`, which the language gives.
    let (key, at) = match forget {
        Some(_) => (vec![ValType::I32], format!(" (i32.const {})", data::AT)),
        None => (Vec::new(), String::new()),
    };
    let forwards = o.params == [&key[..], &e.params[..]].concat()
        && e.results == e.params
        && o.results.is_empty()
        && p.params == key
        && m.params.is_empty()
        && m.results == p.results;
    if !forwards {
        return Ok(None);
    }
    let mut types = Types::default();
    let import = |k: &Keyed<'_>| match &k.role {
        Role::Import(m) => imported(profile, profile.module(m), &k.key),
        Role::Export => unreachable!("an echo IR's import"),
    };
    let mut imports = String::new();
    // Under `refs = index` a slot forwards as it is: `echo`'s argument is
    // the language's, lent to `observe`, and handed back as the result, and
    // `make` hands back the slot `produce` gave it (§13).
    // Under `throws = status` an import's results lead with its status,
    // and are nullable. A nonzero one, a value that fails validation, is
    // rethrown as it was with `("tw:err", "set:")(null)`, so it reaches JS
    // as it does under the other profiles, or under `refs = index` with
    // `set:(0)`.
    let status = profile.throws == Throws::Status;
    let index = profile.refs == Refs::Index;
    let (exn, none) = if index {
        ("i32", "(i32.const 0)")
    } else {
        ("externref", "(ref.null extern)")
    };
    let mut called = vec![("observe", observe, o), ("produce", produce, p)];
    if let Some(forget) = forget {
        called.push(("forget", forget, core(forget)?));
    }
    for (name, k, f) in &called {
        let _ = writeln!(
            imports,
            "  {} (func ${name}{}))",
            import(k),
            types.sig(&l.lang_ty(&l.status(f)))
        );
    }
    if status {
        let _ = writeln!(
            imports,
            "  {} (func $rethrow (param {exn})))",
            imported(profile, profile.name(protocol::ERR), protocol::ERR_SET)
        );
    }
    let args: String = (0..e.params.len())
        .map(|i| format!(" (local.get {i})"))
        .collect();
    let rethrow = |values: &str| format!(" (if (then (call $rethrow {none}){values} (return)))");
    let check = if status {
        rethrow(&args)
    } else {
        String::new()
    };
    // Its status is dropped: deleting an element doesn't throw.
    let forgets = match (forget, status) {
        (None, _) => String::new(),
        (Some(_), false) => format!(" (call $forget{at})"),
        (Some(_), true) => format!(" (drop (call $forget{at}))"),
    };
    let mut make_body = format!(" (call $produce{at})");
    if status {
        let mut locals = String::new();
        let mut sets = String::new();
        let mut gets = String::new();
        let mut zeros = String::new();
        let results: Vec<ValType> = m.results.iter().map(|v| l.lang_val(v)).collect();
        for (i, v) in results.iter().enumerate() {
            let _ = write!(locals, " (local {})", types.ty(&ValType::nullable(v)));
            let _ = write!(sets, " (local.set {})", m.results.len() - 1 - i);
            let _ = write!(gets, " (local.get {i})");
            match v {
                ValType::Ref(r) if !r.nullable => {
                    gets.push_str(" ref.as_non_null");
                    // The results the bridge ignores, of a type with no null.
                    match r.heap {
                        Heap::Extern => {
                            zeros.push_str(" (extern.convert_any (ref.i31 (i32.const 0)))")
                        }
                        Heap::Any => zeros.push_str(" (ref.i31 (i32.const 0))"),
                        Heap::Def(_) => return Ok(None),
                    }
                }
                _ => {
                    let _ = write!(zeros, " (local.get {i})");
                }
            }
        }
        make_body = format!(
            "{locals}{make_body}{sets}{}{forgets}{gets}",
            rethrow(&zeros)
        );
    } else {
        make_body.push_str(&forgets);
    }
    let funcs = format!(
        "  (func (export {}){}{at}{args} (call $observe){check}{args})\n  (func (export {}){}{make_body})\n",
        wat_str(&profile.export(&echo.key)),
        types.sig(&l.lang_ty(&e)),
        wat_str(&profile.export(&make.key)),
        types.sig(&l.lang_ty(&m)),
    );
    let (width, mem) = match profile.memory {
        Some(MemoryWidth::M64) => ("i64", "i64"),
        _ => ("i32", ""),
    };
    let mut runtime = RUNTIME.replace("{P}", width).replace("{MEM}", mem);
    if profile.termination_flag {
        let g = match profile.memory {
            Some(_) => format!("{width} ({width}.const 8)"),
            None => "(mut i32) (i32.const 0)".into(),
        };
        let _ = writeln!(
            runtime,
            "  (global (export {}) {g})",
            wat_str(protocol::TERMINATED)
        );
    }
    let runtime = renamed(runtime, profile);
    let decls = types.decls();
    Ok(Some(format!(
        "(module\n{decls}{imports}{runtime}{funcs})\n"
    )))
}
