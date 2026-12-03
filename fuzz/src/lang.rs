//! A language module for an IR, written from its layouts: the bridge
//! generator's third input.
//!
//! It passes values through. Each import is re-exported as `call:<key>`,
//! and each export forwards to `("test:impl", key)`, so JS on both sides
//! sees what crosses. The exports are the IR's own and those the bridge
//! asks for by name: a callback's trampoline, a handle's drop.

use std::fmt::Write;

use ts_gen_abi::ir::{FnType, Ir, Path, Type, TypeRef};
use ts_gen_abi::key::{Keyed, Keys, Role};
use ts_gen_abi::layout::{self, spill_name, Def, FuncType, Heap, Layouts, Storage, ValType};
use ts_gen_abi::profile::{MemoryWidth, Profile, Results};
use ts_gen_abi::resolve::Context;
use ts_gen_abi::{keyed, protocol, text, union};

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

/// The derived variants of `k` (§7) a language can import: those of a
/// `buffer` name `ArrayBuffer` and `ArrayBufferView`, which the IR or a
/// lib has to declare.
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

/// The pass-through language module of `ir` under `profile`, as WAT,
/// exporting `asked` too. An error is a layout that can't be computed.
pub fn passthrough(ir: &Ir, profile: &Profile, asked: &[String]) -> layout::Result<String> {
    let l = Layouts::new(ir, profile);
    let keys = Keys::new(ir);
    let mut types = Types::default();
    let (mut imports, mut funcs) = (String::new(), String::new());
    if profile.results == Results::Single {
        for vt in protocol::SPILL_TYPES {
            let _ = writeln!(
                imports,
                "  (import \"tw:ret\" \"{vt}\" (func $ret_{vt} (result {vt})))\n  (import \"tw:ret\" \"push:{vt}\" (func $push_{vt} (param {vt})))"
            );
        }
    }
    let mut n = 0;
    let mut import = |module: &str, key: &str, f: &FuncType| -> layout::Result<()> {
        let lc = l.lang_core(f)?;
        let (isig, sig) = (types.sig(&lc.ty), types.sig(f));
        let _ = writeln!(
            imports,
            "  (import {} {} (func $i{n}{isig}))",
            wat_str(module),
            wat_str(key)
        );
        let mut body = String::new();
        for i in 0..f.params.len() {
            let _ = write!(body, " (local.get {i})");
        }
        let _ = write!(body, " (call $i{n})");
        // The spilled slots are popped after slot 0, so the forwarder keeps
        // the full signature.
        for v in &lc.spill {
            let _ = write!(body, " (call $ret_{})", spill_name(v).unwrap());
            if matches!(v, ValType::Ref(r) if !r.nullable) {
                body.push_str(" ref.as_non_null");
            }
        }
        let _ = writeln!(
            funcs,
            "  (func (export {}){sig}{body})",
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
        import(module, &k.key, &l.member(k, &[])?.core())?;
        for (key, tys) in variants(&keys, k) {
            import(module, &key, &l.member_as(k, &[], Some(&tys))?.core())?;
        }
    }
    // A callback type is named by its canonical spelling as the member
    // erases it (§13), which keeps a type parameter's name: its layout is
    // read where the member is.
    let mut callbacks: Vec<(String, FnType, &Context)> = Vec::new();
    for k in &members {
        let m = k.member;
        for t in m.params.iter().map(|p| &p.ty).chain([&m.result]) {
            keyed::erased(&keys.symbols, t, &k.cx).walk(&mut |t| {
                if let Type::Fn(f) = t {
                    callbacks.push((keys.ty(t, &k.cx), (**f).clone(), &k.cx));
                }
            });
        }
    }
    let mut exports: Vec<(String, FuncType)> = Vec::new();
    for k in members.iter().filter(|k| k.role == Role::Export) {
        exports.push((k.key.clone(), l.member(k, &[])?.core()));
    }
    for name in asked {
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
        exports.push((name.clone(), f));
    }
    for (x, (key, f)) in exports.iter().enumerate() {
        let lc = l.lang_core(f)?;
        let (sig, esig) = (types.sig(f), types.sig(&lc.ty));
        let _ = writeln!(
            imports,
            "  (import \"test:impl\" {} (func $x{x}{sig}))",
            wat_str(key)
        );
        let mut body = String::new();
        for i in 0..f.params.len() {
            let _ = write!(body, " (local.get {i})");
        }
        let _ = write!(body, " (call $x{x})");
        if !lc.spill.is_empty() {
            let mut locals = String::new();
            for (j, v) in f.results.iter().enumerate() {
                let _ = write!(locals, " (local $r{j} {})", types.ty(v));
            }
            for j in (0..f.results.len()).rev() {
                let _ = write!(body, " (local.set $r{j})");
            }
            for (j, v) in lc.spill.iter().enumerate() {
                let vt = spill_name(v).unwrap();
                let _ = write!(body, " (call $push_{vt} (local.get $r{}))", j + 1);
            }
            body = format!("{locals}{body} (local.get $r0)");
        }
        let _ = writeln!(funcs, "  (func (export {}){esig}{body})", wat_str(key));
    }
    let (p, mem) = match profile.memory {
        Some(MemoryWidth::M64) => ("i64", "i64"),
        _ => ("i32", ""),
    };
    let mut runtime = RUNTIME.replace("{P}", p).replace("{MEM}", mem);
    if profile.results == Results::Single {
        // The bridge defines the table for its spill.
        runtime = runtime.replace("(table $tab (export \"tw:table\")", "(table $tab");
        for g in [
            protocol::TABLE_STACK_BASE,
            protocol::TABLE_CONST_BASE,
            protocol::TABLE_HEAP_BASE,
        ] {
            runtime = runtime.replace(&format!("(global (export {})", wat_str(g)), "(global");
        }
    }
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
    let decls = types.decls();
    Ok(format!("(module\n{decls}{imports}{runtime}{funcs})\n"))
}

/// The echo language module of a [`crate::gen::data`] IR: `echo` lends its
/// argument to `observe` and returns it, and `make` returns what `produce`
/// gives. `None` when the type's wire differs by direction, so that a
/// value can't be forwarded as it is.
pub fn echo(ir: &Ir, profile: &Profile) -> layout::Result<Option<String>> {
    let l = Layouts::new(ir, profile);
    let keys = Keys::new(ir);
    let members = keys.members();
    let named = |name: &str| {
        let k = members.iter().find(|k| k.member.kind.name() == Some(name));
        k.expect("an echo IR's member")
    };
    let [observe, produce, echo, make] = ["observe", "produce", "echo", "make"].map(named);
    let core = |k: &Keyed<'_>| l.member(k, &[]).map(|s| s.core());
    let (o, p, e, m) = (core(observe)?, core(produce)?, core(echo)?, core(make)?);
    let forwards = o.params == e.params
        && e.results == e.params
        && o.results.is_empty()
        && p.params.is_empty()
        && m.params.is_empty()
        && m.results == p.results;
    if !forwards {
        return Ok(None);
    }
    let mut types = Types::default();
    let module = |k: &Keyed<'_>| match &k.role {
        Role::Import(m) => wat_str(m),
        Role::Export => unreachable!("an echo IR's import"),
    };
    let mut imports = String::new();
    for (name, k, f) in [("observe", observe, &o), ("produce", produce, &p)] {
        let _ = writeln!(
            imports,
            "  (import {} {} (func ${name}{}))",
            module(k),
            wat_str(&k.key),
            types.sig(f)
        );
    }
    let args: String = (0..e.params.len())
        .map(|i| format!(" (local.get {i})"))
        .collect();
    let funcs = format!(
        "  (func (export {}){}{args} (call $observe){args})\n  (func (export {}){} (call $produce))\n",
        wat_str(&echo.key),
        types.sig(&e),
        wat_str(&make.key),
        types.sig(&m),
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
    let decls = types.decls();
    Ok(Some(format!(
        "(module\n{decls}{imports}{runtime}{funcs})\n"
    )))
}
