//! The bridge module (IR.md §11, §15).
//!
//! It provides every import whose wire holds a GC carrier: a forwarder with
//! the language's exact wire type translates each GC value into its linear
//! form in the bridge's scratch memory and table, calls the glue, and
//! translates the results back. Scratch is a stack: each forwarder restores
//! it on the way out, including on unwind, through an exception handler.

use std::collections::HashMap;
use std::fmt::Write;

use ts_gen_abi::layout::spill_name;
use ts_gen_abi::layout::{
    scalar_storage, Def, EnumLayout, FuncType, Heap, Kind, LangCore, Layouts, Lend, Repr, Shape,
    Signature, Storage, ValType,
};
use ts_gen_abi::profile::{
    Carrier, Eh, Encoding, Refs, Results, Stack, StrCarrier, Throws, Validation,
};
use ts_gen_abi::protocol;

use crate::form::{Forms, Jv, Num, Store};
use crate::plan::Func;
use crate::{unsupported, Result};

pub struct Wat<'a, 'b> {
    l: &'b Layouts<'a>,
    f: &'b Forms,
    defs: Vec<Def>,
    funcs: Vec<String>,
    imports: Vec<String>,
    memo: HashMap<String, String>,
    n: usize,
    pub js_string: bool,
    /// Whether the glue lowers `arr<str>` through `allocn`.
    pub allocn: bool,
    /// Whether the glue tests what unwound a call into the language
    /// through `rethrow_uncatchable`.
    pub uncatchable: bool,
    /// Whether the bridge allocates table slots, or the language imports
    /// the allocator: the allocator and its exports are emitted (§14).
    pub table_alloc: bool,
    /// The function types of the language exports reached through the
    /// `entries` table, by slot.
    entries: Vec<String>,
    /// Whether it has JSPI roots or suspending wrappers (§16).
    jspi: bool,
    /// The promising roots, `p{k}`.
    roots: usize,
}

/// A function under construction.
struct Fb {
    params: Vec<(String, String)>,
    results: Vec<String>,
    locals: Vec<(String, String)>,
    code: Vec<String>,
    n: usize,
}

impl Fb {
    fn new() -> Fb {
        Fb {
            params: Vec::new(),
            results: Vec::new(),
            locals: Vec::new(),
            code: Vec::new(),
            n: 0,
        }
    }

    fn param(&mut self, ty: String) -> String {
        let n = format!("$p{}", self.params.len());
        self.params.push((n.clone(), ty));
        n
    }

    fn local(&mut self, ty: impl Into<String>) -> String {
        self.n += 1;
        let n = format!("$l{}", self.n);
        self.locals.push((n.clone(), ty.into()));
        n
    }

    fn op(&mut self, s: impl Into<String>) {
        self.code.push(s.into());
    }

    fn finish(self, head: &str) -> String {
        let mut s = format!("  (func {head}");
        for (n, t) in &self.params {
            let _ = write!(s, " (param {n} {t})");
        }
        if !self.results.is_empty() {
            let _ = write!(s, " (result {})", self.results.join(" "));
        }
        s.push('\n');
        for (n, t) in &self.locals {
            let _ = writeln!(s, "    (local {n} {t})");
        }
        for c in &self.code {
            let _ = writeln!(s, "    {c}");
        }
        s.push_str("  )");
        s
    }
}

fn load(num: Num) -> &'static str {
    match num {
        Num::I8 => "i32.load8_s",
        Num::U8 => "i32.load8_u",
        Num::I16 => "i32.load16_s",
        Num::U16 => "i32.load16_u",
        Num::I32 => "i32.load",
        Num::I64 => "i64.load",
        Num::F32 => "f32.load",
        Num::F64 => "f64.load",
        Num::F16 => unreachable!("scratch holds `f16` as `f32`"),
    }
}

fn store(num: Num) -> &'static str {
    match num {
        Num::I8 | Num::U8 => "i32.store8",
        Num::I16 | Num::U16 => "i32.store16",
        Num::I32 => "i32.store",
        Num::I64 => "i64.store",
        Num::F32 => "f32.store",
        Num::F64 => "f64.store",
        Num::F16 => unreachable!("scratch holds `f16` as `f32`"),
    }
}

/// The byte width of a GC array storage, for the scratch copy.
fn storage_size(s: &Storage) -> u32 {
    match s {
        Storage::I8 => 1,
        Storage::I16 => 2,
        Storage::Val(v) => v.size(),
    }
}

impl<'a, 'b> Wat<'a, 'b> {
    pub fn new(l: &'b Layouts<'a>, f: &'b Forms) -> Wat<'a, 'b> {
        Wat {
            l,
            f,
            defs: Vec::new(),
            funcs: Vec::new(),
            imports: Vec::new(),
            memo: HashMap::new(),
            n: 0,
            js_string: false,
            entries: Vec::new(),
            allocn: false,
            uncatchable: false,
            table_alloc: false,
            jspi: false,
            roots: 0,
        }
    }

    fn def(&mut self, d: &Def) -> String {
        let mut inner = Vec::new();
        ValType::Ref(ts_gen_abi::layout::RefType {
            nullable: true,
            heap: Heap::Def(Box::new(d.clone())),
        })
        .defs(&mut inner);
        for d in inner {
            if !self.defs.contains(&d) {
                self.defs.push(d);
            }
        }
        format!("$d{}", self.defs.iter().position(|x| x == d).unwrap())
    }

    pub fn ty_name(&mut self, v: &ValType) -> String {
        self.ty(v)
    }

    fn ty(&mut self, v: &ValType) -> String {
        match v {
            ValType::I32 => "i32".into(),
            ValType::I64 => "i64".into(),
            ValType::F32 => "f32".into(),
            ValType::F64 => "f64".into(),
            ValType::Ref(r) => {
                let heap = match &r.heap {
                    Heap::Extern => "extern".to_string(),
                    Heap::Any => "any".to_string(),
                    Heap::Def(d) => self.def(d),
                };
                match (&r.heap, r.nullable) {
                    (Heap::Extern, true) => "externref".into(),
                    (Heap::Any, true) => "anyref".into(),
                    (_, true) => format!("(ref null {heap})"),
                    (_, false) => format!("(ref {heap})"),
                }
            }
        }
    }

    fn storage(&mut self, s: &Storage) -> String {
        match s {
            Storage::I8 => "i8".into(),
            Storage::I16 => "i16".into(),
            Storage::Val(v) => self.ty(v),
        }
    }

    fn helper(
        &mut self,
        key: String,
        build: impl FnOnce(&mut Self, &str) -> Result<String>,
    ) -> Result<String> {
        if let Some(n) = self.memo.get(&key) {
            return Ok(n.clone());
        }
        self.n += 1;
        let name = format!("$h{}", self.n);
        self.memo.insert(key, name.clone());
        let src = build(self, &name)?;
        self.funcs.push(src);
        Ok(name)
    }

    fn wire(&self, r: &Repr) -> Result<Vec<ValType>> {
        Ok(self.l.wire(r)?)
    }

    /// The nullable form of a value type, as helpers take and return it.
    fn loose(&mut self, v: &ValType) -> String {
        self.ty(&v.nullable())
    }

    /// Calls `r`'s translation into its glue wire on `ins`, returning
    /// locals holding the glue wire values.
    fn ser(&mut self, fb: &mut Fb, r: &Repr, ins: &[String]) -> Result<Vec<String>> {
        if !self.f.has_gc(r) {
            return Ok(ins.to_vec());
        }
        let h = self.ser_fn(r)?;
        for i in ins {
            fb.op(format!("local.get {i}"));
        }
        fb.op(format!("call {h}"));
        let outs: Vec<String> = self.f.jsw(r)?.iter().map(|j| fb.local(j.wat())).collect();
        for o in outs.iter().rev() {
            fb.op(format!("local.set {o}"));
        }
        Ok(outs)
    }

    /// Calls the translation of `r`'s glue wire values `ins` back into its
    /// wire, returning locals of the exact wire types.
    fn de(&mut self, fb: &mut Fb, r: &Repr, ins: &[String]) -> Result<Vec<String>> {
        if !self.f.has_gc(r) {
            return Ok(ins.to_vec());
        }
        let h = self.de_fn(r)?;
        for i in ins {
            fb.op(format!("local.get {i}"));
        }
        fb.op(format!("call {h}"));
        let wire = self.wire(r)?;
        let outs: Vec<String> = wire
            .iter()
            .map(|v| {
                let t = self.loose(v);
                fb.local(t)
            })
            .collect();
        for o in outs.iter().rev() {
            fb.op(format!("local.set {o}"));
        }
        // Narrow non-null results back to their exact types.
        let mut exact = Vec::new();
        for (o, v) in outs.iter().zip(&wire) {
            if matches!(v, ValType::Ref(r) if !r.nullable) {
                let t = self.ty(v);
                let x = fb.local(t);
                fb.op(format!("(local.set {x} (ref.as_non_null (local.get {o})))"));
                exact.push(x);
            } else {
                exact.push(o.clone());
            }
        }
        Ok(exact)
    }

    fn sig(&mut self, fb: &mut Fb, ins: &[String], outs: &[String]) -> Vec<String> {
        let ps: Vec<String> = ins.iter().map(|t| fb.param(t.clone())).collect();
        fb.results = outs.to_vec();
        ps
    }

    fn ser_fn(&mut self, r: &Repr) -> Result<String> {
        if let Some(vec) = r.lent() {
            return self.ser_fn(&vec);
        }
        let key = format!("ser {:?}", r.kind);
        let r = r.clone();
        self.helper(key, move |w, name| {
            let mut fb = Fb::new();
            let wire = w.wire(&r)?;
            let ins: Vec<String> = wire.iter().map(|v| w.loose(v)).collect();
            let outs: Vec<String> = w.f.jsw(&r)?.iter().map(|j| j.wat().to_string()).collect();
            let ps = w.sig(&mut fb, &ins, &outs);
            match &r.kind {
                Kind::Str { carrier: StrCarrier::Gc(Encoding::Utf8), .. } | Kind::Vec { carrier: Carrier::Gc, .. } => {
                    let unit = match &r.kind {
                        Kind::Vec { .. } => match &wire[0] {
                            ValType::Ref(rt) => match &rt.heap {
                                Heap::Def(d) => match &**d {
                                    Def::Array(s) => s.clone(),
                                    _ => unreachable!(),
                                },
                                _ => unreachable!(),
                            },
                            _ => unreachable!(),
                        },
                        _ => Storage::I8,
                    };
                    w.ser_bytes(&mut fb, &ps[0], &wire[0], &unit)?;
                }
                Kind::Str { carrier: StrCarrier::Gc(Encoding::Wtf16), .. } => {
                    w.js_string = true;
                    fb.op(format!(
                        "(if (result externref) (ref.is_null (local.get {p})) (then (ref.null extern)) (else (call $js_from (local.get {p}) (i32.const 0) (array.len (local.get {p})))))",
                        p = ps[0]
                    ));
                }
                Kind::Array { elem, carrier: Carrier::Gc, .. } => w.ser_array(&mut fb, &ps[0], &wire[0], elem)?,
                Kind::Tuple { elems, nullable, .. } => {
                    let mut at = 0;
                    let mut all = Vec::new();
                    if *nullable {
                        all.push(ps[0].clone());
                        at = 1;
                    }
                    for e in elems {
                        let n = w.wire(e)?.len();
                        all.extend(w.ser(&mut fb, e, &ps[at..at + n])?);
                        at += n;
                    }
                    for o in all {
                        fb.op(format!("local.get {o}"));
                    }
                }
                Kind::Enum { layout, .. } => w.ser_enum(&mut fb, &ps, layout)?,
                Kind::Handle { .. } | Kind::Fn { .. } | Kind::Erased { .. } => {
                    fb.op(format!("(extern.convert_any (local.get {}))", ps[0]));
                }
                _ => return unsupported(format!("translating `{}`", r.ty)),
            }
            Ok(fb.finish(name))
        })
    }

    fn de_fn(&mut self, r: &Repr) -> Result<String> {
        let key = format!("de {:?}", r.kind);
        let r = r.clone();
        self.helper(key, move |w, name| {
            let mut fb = Fb::new();
            let wire = w.wire(&r)?;
            let ins: Vec<String> = w.f.jsw(&r)?.iter().map(|j| j.wat().to_string()).collect();
            let outs: Vec<String> = wire.iter().map(|v| w.loose(v)).collect();
            let ps = w.sig(&mut fb, &ins, &outs);
            match &r.kind {
                Kind::Str {
                    carrier: StrCarrier::Gc(Encoding::Utf8),
                    ..
                }
                | Kind::Vec {
                    carrier: Carrier::Gc,
                    ..
                } => {
                    let unit = match &wire[0] {
                        ValType::Ref(rt) => match &rt.heap {
                            Heap::Def(d) => match &**d {
                                Def::Array(s) => s.clone(),
                                _ => unreachable!(),
                            },
                            _ => unreachable!(),
                        },
                        _ => unreachable!(),
                    };
                    w.de_bytes(&mut fb, &ps, &wire[0], &unit)?;
                }
                Kind::Str {
                    carrier: StrCarrier::Gc(Encoding::Wtf16),
                    ..
                } => {
                    w.js_string = true;
                    let t = w.loose(&wire[0]);
                    let d = t
                        .trim_start_matches("(ref null ")
                        .trim_end_matches(')')
                        .to_string();
                    let a = fb.local(t.clone());
                    fb.op(format!(
                        "(if (ref.is_null (local.get {p})) (then (return (ref.null {d}))))",
                        p = ps[0]
                    ));
                    fb.op(format!(
                        "(local.set {a} (array.new_default {d} (call $js_length (local.get {p}))))",
                        p = ps[0]
                    ));
                    fb.op(format!(
                        "(drop (call $js_into (local.get {p}) (local.get {a}) (i32.const 0)))",
                        p = ps[0]
                    ));
                    fb.op(format!("local.get {a}"));
                }
                Kind::Array {
                    elem,
                    carrier: Carrier::Gc,
                    ..
                } => w.de_array(&mut fb, &ps, &wire[0], elem)?,
                Kind::Tuple {
                    elems, nullable, ..
                } => {
                    let mut at = 0;
                    let mut all = Vec::new();
                    if *nullable {
                        all.push(ps[0].clone());
                        at = 1;
                    }
                    for e in elems {
                        let n = w.f.jsw(e)?.len();
                        all.extend(w.de(&mut fb, e, &ps[at..at + n])?);
                        at += n;
                    }
                    for o in all {
                        fb.op(format!("local.get {o}"));
                    }
                }
                Kind::Enum { layout, .. } => w.de_enum(&mut fb, &ps, layout)?,
                Kind::Handle { .. } | Kind::Fn { .. } | Kind::Erased { .. } => {
                    fb.op(format!("(any.convert_extern (local.get {}))", ps[0]));
                }
                _ => return unsupported(format!("translating `{}`", r.ty)),
            }
            Ok(fb.finish(name))
        })
    }

    /// A string or `vec` array into scratch bytes: `(ptr, len)`, with
    /// `len = -1` for null.
    fn ser_bytes(&mut self, fb: &mut Fb, a: &str, ty: &ValType, unit: &Storage) -> Result<()> {
        let d = self.def_of(ty);
        let size = storage_size(unit);
        let (get, st) = match unit {
            Storage::I8 => ("array.get_u", "i32.store8"),
            Storage::I16 => ("array.get_u", "i32.store16"),
            Storage::Val(ValType::I32) => ("array.get", "i32.store"),
            Storage::Val(ValType::I64) => ("array.get", "i64.store"),
            Storage::Val(ValType::F32) => ("array.get", "f32.store"),
            Storage::Val(ValType::F64) => ("array.get", "f64.store"),
            _ => return unsupported("a reference `vec`"),
        };
        let n = fb.local("i32");
        let p = fb.local("i32");
        let i = fb.local("i32");
        fb.op(format!(
            "(if (ref.is_null (local.get {a})) (then (return (i32.const 0) (i32.const -1))))"
        ));
        fb.op(format!("(local.set {n} (array.len (local.get {a})))"));
        fb.op(format!("(local.set {p} (call $salloc (i32.mul (local.get {n}) (i32.const {size})) (i32.const {size})))"));
        fb.op(format!(
            "(block $b (loop $l (br_if $b (i32.ge_u (local.get {i}) (local.get {n}))) ({st} (i32.add (local.get {p}) (i32.mul (local.get {i}) (i32.const {size}))) ({get} {d} (local.get {a}) (local.get {i}))) (local.set {i} (i32.add (local.get {i}) (i32.const 1))) (br $l)))"
        ));
        fb.op(format!("local.get {p}"));
        fb.op(format!("local.get {n}"));
        Ok(())
    }

    fn de_bytes(&mut self, fb: &mut Fb, ps: &[String], ty: &ValType, unit: &Storage) -> Result<()> {
        let d = self.def_of(ty);
        let size = storage_size(unit);
        let ld = match unit {
            Storage::I8 => "i32.load8_u",
            Storage::I16 => "i32.load16_u",
            Storage::Val(ValType::I32) => "i32.load",
            Storage::Val(ValType::I64) => "i64.load",
            Storage::Val(ValType::F32) => "f32.load",
            Storage::Val(ValType::F64) => "f64.load",
            _ => return unsupported("a reference `vec`"),
        };
        let (p, n) = (&ps[0], &ps[1]);
        let t = self.loose(ty);
        let a = fb.local(t);
        let i = fb.local("i32");
        fb.op(format!(
            "(if (i32.eq (local.get {n}) (i32.const -1)) (then (return (ref.null {d}))))"
        ));
        fb.op(format!(
            "(local.set {a} (array.new_default {d} (local.get {n})))"
        ));
        fb.op(format!(
            "(block $b (loop $l (br_if $b (i32.ge_u (local.get {i}) (local.get {n}))) (array.set {d} (local.get {a}) (local.get {i}) ({ld} (i32.add (local.get {p}) (i32.mul (local.get {i}) (i32.const {size}))))) (local.set {i} (i32.add (local.get {i}) (i32.const 1))) (br $l)))"
        ));
        fb.op(format!("local.get {a}"));
        Ok(())
    }

    fn def_of(&mut self, ty: &ValType) -> String {
        match ty {
            ValType::Ref(r) => match &r.heap {
                Heap::Def(d) => self.def(d),
                _ => unreachable!("not a GC type"),
            },
            _ => unreachable!("not a GC type"),
        }
    }

    /// The element's wire values from an array element on the stack.
    fn elem_parts(&mut self, fb: &mut Fb, elem: &Repr) -> Result<Vec<String>> {
        let wire = self.wire(elem)?;
        let e = self.l.gc_elem(elem)?;
        let t = self.storage(&e);
        let v = fb.local(t);
        fb.op(format!("local.set {v}"));
        if wire.len() == 1 {
            return Ok(vec![v]);
        }
        let Storage::Val(sty) = &e else {
            unreachable!()
        };
        let sd = self.def_of(sty);
        let mut out = Vec::new();
        for (k, f) in wire.iter().enumerate() {
            let ft = self.ty(f);
            let x = fb.local(ft);
            fb.op(format!(
                "(local.set {x} (struct.get {sd} {k} (local.get {v})))"
            ));
            out.push(x);
        }
        Ok(out)
    }

    fn ser_array(&mut self, fb: &mut Fb, a: &str, ty: &ValType, elem: &Repr) -> Result<()> {
        if let Kind::Scalar(s) = elem.kind {
            return self.ser_bytes(fb, a, ty, &scalar_storage(s));
        }
        let d = self.def_of(ty);
        let e = self.f.elem(elem, crate::form::Space::Scratch)?;
        let n = fb.local("i32");
        let p = fb.local("i32");
        let x0 = fb.local("i32");
        let i = fb.local("i32");
        let o = fb.local("i32");
        let x = fb.local("i32");
        let mut nulls = Vec::new();
        if e.size > 0 {
            nulls.push("(i32.const 0)");
        }
        if e.refs > 0 {
            nulls.push("(i32.const 0)");
        }
        nulls.push("(i32.const -1)");
        fb.op(format!(
            "(if (ref.is_null (local.get {a})) (then (return {})))",
            nulls.join(" ")
        ));
        fb.op(format!("(local.set {n} (array.len (local.get {a})))"));
        if e.size > 0 {
            fb.op(format!(
                "(local.set {p} (call $salloc (i32.mul (local.get {n}) (i32.const {})) (i32.const {})))",
                e.size, e.align
            ));
        }
        if e.refs > 0 {
            fb.op(format!(
                "(local.set {x0} (call $stalloc (i32.mul (local.get {n}) (i32.const {}))))",
                e.refs
            ));
        }
        fb.op("(block $b (loop $l");
        fb.op(format!(
            "(br_if $b (i32.ge_u (local.get {i}) (local.get {n})))"
        ));
        fb.op(format!(
            "(local.set {o} (i32.add (local.get {p}) (i32.mul (local.get {i}) (i32.const {}))))",
            e.size
        ));
        fb.op(format!(
            "(local.set {x} (i32.add (local.get {x0}) (i32.mul (local.get {i}) (i32.const {}))))",
            e.refs
        ));
        fb.op(format!("(array.get {d} (local.get {a}) (local.get {i}))"));
        let parts = self.elem_parts(fb, elem)?;
        let jsw = self.ser(fb, elem, &parts)?;
        for (st, v) in e.stores.iter().zip(&jsw) {
            self.store_elem(fb, st, v, &o, &x);
        }
        fb.op(format!(
            "(local.set {i} (i32.add (local.get {i}) (i32.const 1)))"
        ));
        fb.op("(br $l)))");
        if e.size > 0 {
            fb.op(format!("local.get {p}"));
        }
        if e.refs > 0 {
            fb.op(format!("local.get {x0}"));
        }
        fb.op(format!("local.get {n}"));
        Ok(())
    }

    fn de_array(&mut self, fb: &mut Fb, ps: &[String], ty: &ValType, elem: &Repr) -> Result<()> {
        if let Kind::Scalar(s) = elem.kind {
            return self.de_bytes(fb, ps, ty, &scalar_storage(s));
        }
        let d = self.def_of(ty);
        let e = self.f.elem(elem, crate::form::Space::Scratch)?;
        let mut at = 0;
        let p = if e.size > 0 {
            at += 1;
            Some(ps[0].clone())
        } else {
            None
        };
        let x0 = if e.refs > 0 {
            at += 1;
            Some(ps[at - 1].clone())
        } else {
            None
        };
        let n = ps[at].clone();
        let t = self.loose(ty);
        let a = fb.local(t);
        let i = fb.local("i32");
        let o = fb.local("i32");
        let x = fb.local("i32");
        fb.op(format!(
            "(if (i32.eq (local.get {n}) (i32.const -1)) (then (return (ref.null {d}))))"
        ));
        fb.op(format!(
            "(if (i32.eqz (local.get {n})) (then (return (array.new_fixed {d} 0))))"
        ));
        fb.op("(block $b (loop $l");
        fb.op(format!(
            "(br_if $b (i32.ge_u (local.get {i}) (local.get {n})))"
        ));
        let pv = p
            .as_deref()
            .map(|p| format!("(local.get {p})"))
            .unwrap_or("(i32.const 0)".into());
        let xv = x0
            .as_deref()
            .map(|x| format!("(local.get {x})"))
            .unwrap_or("(i32.const 0)".into());
        fb.op(format!(
            "(local.set {o} (i32.add {pv} (i32.mul (local.get {i}) (i32.const {}))))",
            e.size
        ));
        fb.op(format!(
            "(local.set {x} (i32.add {xv} (i32.mul (local.get {i}) (i32.const {}))))",
            e.refs
        ));
        let jsw: Vec<String> = e
            .stores
            .iter()
            .zip(self.f.jsw(elem)?)
            .map(|(st, j)| self.load_elem(fb, st, j, &o, &x))
            .collect();
        let parts = self.de(fb, elem, &jsw)?;
        let wire = self.wire(elem)?;
        if wire.len() == 1 {
            fb.op(format!("local.get {}", parts[0]));
        } else {
            let Storage::Val(sty) = self.l.gc_elem(elem)? else {
                unreachable!()
            };
            let sd = self.def_of(&sty);
            for v in &parts {
                fb.op(format!("local.get {v}"));
            }
            fb.op(format!("struct.new {sd}"));
        }
        let et = self.storage(&self.l.gc_elem(elem)?);
        let ev = fb.local(et);
        fb.op(format!("local.set {ev}"));
        fb.op(format!(
            "(if (i32.eqz (local.get {i})) (then (local.set {a} (array.new {d} (local.get {ev}) (local.get {n})))) (else (array.set {d} (local.get {a}) (local.get {i}) (local.get {ev}))))"
        ));
        fb.op(format!(
            "(local.set {i} (i32.add (local.get {i}) (i32.const 1)))"
        ));
        fb.op("(br $l)))");
        fb.op(format!("local.get {a}"));
        Ok(())
    }

    fn store_elem(&mut self, fb: &mut Fb, st: &Store, v: &str, o: &str, x: &str) {
        match *st {
            Store::Num { off, num } => fb.op(format!(
                "({} offset={off} (local.get {o}) (local.get {v}))",
                store(num)
            )),
            Store::Niche { off, num, niche } => {
                let (ty, eq) = if num == Num::I64 {
                    ("i64", "i64.eq")
                } else {
                    ("i32", "i32.eq")
                };
                fb.op(format!(
                    "(if ({eq} (local.get {v}) ({ty}.const {niche})) (then (i32.store8 offset={off} (local.get {o}) (i32.const 0)) ({} offset={} (local.get {o}) ({ty}.const 0))) (else (i32.store8 offset={off} (local.get {o}) (i32.const 1)) ({} offset={} (local.get {o}) (local.get {v}))))",
                    store(num),
                    off + 1,
                    store(num),
                    off + 1
                ));
            }
            Store::Flag { off } => fb.op(format!(
                "(i32.store8 offset={off} (local.get {o}) (local.get {v}))"
            )),
            Store::Ref { idx } => fb.op(format!(
                "(table.set $st (i32.add (local.get {x}) (i32.const {idx})) (local.get {v}))"
            )),
            Store::Conv { .. } | Store::Arm { .. } => {
                unreachable!("scratch holds no converted elements")
            }
        }
    }

    fn load_elem(&mut self, fb: &mut Fb, st: &Store, j: Jv, o: &str, x: &str) -> String {
        let v = fb.local(j.wat());
        match *st {
            Store::Num { off, num } => fb.op(format!(
                "(local.set {v} ({} offset={off} (local.get {o})))",
                load(num)
            )),
            Store::Niche { off, num, niche } => {
                let ty = if num == Num::I64 { "i64" } else { "i32" };
                fb.op(format!(
                    "(local.set {v} (if (result {ty}) (i32.load8_u offset={off} (local.get {o})) (then ({} offset={} (local.get {o}))) (else ({ty}.const {niche}))))",
                    load(num),
                    off + 1
                ));
            }
            Store::Flag { off } => fb.op(format!(
                "(local.set {v} (i32.load8_u offset={off} (local.get {o})))"
            )),
            Store::Ref { idx } => fb.op(format!(
                "(local.set {v} (table.get $st (i32.add (local.get {x}) (i32.const {idx}))))"
            )),
            Store::Conv { .. } | Store::Arm { .. } => {
                unreachable!("scratch holds no converted elements")
            }
        }
        v
    }

    /// Per-arm regions on the glue wire, shared slots on the wire (§8).
    fn regions(&self, e: &EnumLayout) -> Result<Vec<(usize, usize)>> {
        let mut out = Vec::new();
        let mut at = 1;
        for a in &e.arms {
            let mut n = 0;
            for p in &a.payload {
                n += self.f.jsw(p)?.len();
            }
            out.push((at, n));
            at += n;
        }
        Ok(out)
    }

    fn ser_enum(&mut self, fb: &mut Fb, ps: &[String], e: &EnumLayout) -> Result<()> {
        let Shape::Payload { slots } = &e.shape else {
            unreachable!("only payload enums hold GC values")
        };
        let jsw = self.f.jsw(&Repr {
            ty: e.path.clone(),
            erased: None,
            kind: Kind::Enum {
                layout: std::rc::Rc::new(e.clone()),
                nullable: false,
            },
            js_null: false,
        })?;
        let outs: Vec<String> = jsw.iter().map(|j| fb.local(j.wat())).collect();
        let _ = slots;
        fb.op(format!("(local.set {} (local.get {}))", outs[0], ps[0]));
        for (a, (at, n)) in e.arms.iter().zip(self.regions(e)?) {
            if a.payload.is_empty() {
                continue;
            }
            fb.op(format!(
                "(if (i32.eq (local.get {}) (i32.const {})) (then",
                ps[0], a.index
            ));
            let mut k = 0;
            let mut vals = Vec::new();
            for p in &a.payload {
                let m = self.wire(p)?.len();
                let ins: Vec<String> = a.slots[k..k + m]
                    .iter()
                    .map(|s| ps[1 + s].clone())
                    .collect();
                vals.extend(self.ser(fb, p, &ins)?);
                k += m;
            }
            for (o, v) in outs[at..at + n].iter().zip(vals) {
                fb.op(format!("(local.set {o} (local.get {v}))"));
            }
            fb.op("))");
        }
        for o in outs {
            fb.op(format!("local.get {o}"));
        }
        Ok(())
    }

    fn de_enum(&mut self, fb: &mut Fb, ps: &[String], e: &EnumLayout) -> Result<()> {
        let Shape::Payload { slots } = &e.shape else {
            unreachable!("only payload enums hold GC values")
        };
        let outs: Vec<String> = slots
            .iter()
            .map(|s| {
                let t = self.loose(s);
                fb.local(t)
            })
            .collect();
        for (a, (at, n)) in e.arms.iter().zip(self.regions(e)?) {
            if a.payload.is_empty() {
                continue;
            }
            fb.op(format!(
                "(if (i32.eq (local.get {}) (i32.const {})) (then",
                ps[0], a.index
            ));
            let mut k = 0;
            let mut vals = Vec::new();
            for p in &a.payload {
                let m = self.f.jsw(p)?.len();
                vals.extend(self.de(fb, p, &ps[at + k..at + k + m])?);
                k += m;
            }
            let _ = n;
            for (s, v) in a.slots.iter().zip(vals) {
                fb.op(format!("(local.set {} (local.get {v}))", outs[*s]));
            }
            fb.op("))");
        }
        fb.op(format!("local.get {}", ps[0]));
        for o in outs {
            fb.op(format!("local.get {o}"));
        }
        Ok(())
    }

    /// The forwarder for a GC import: the language's exact wire, over the
    /// glue function `glue`.
    /// Returns the glue's return area, when its results use one.
    pub fn forwarder(
        &mut self,
        export: &str,
        glue: &str,
        func: &Func<'_>,
        area: Option<&RetArea>,
    ) -> Result<()> {
        let mut gin = Vec::new();
        let mut gout = Vec::new();
        for p in &func.sig.params {
            gin.extend(self.f.jsw(&p.repr)?.iter().map(|j| j.wat()));
        }
        for r in &func.sig.results {
            gout.extend(self.f.jsw(&r.repr)?.iter().map(|j| j.wat()));
        }
        let mut imp = format!("  (import \"{GLUE}\" \"{glue}\" (func ${glue}");
        if !gin.is_empty() {
            let _ = write!(imp, " (param {})", gin.join(" "));
        }
        if let Some(a) = area {
            let _ = write!(imp, " (result {})", gout[a.direct]);
        } else if !gout.is_empty() {
            let _ = write!(imp, " (result {})", gout.join(" "));
        }
        imp.push_str("))");
        self.imports.push(imp);

        let mut fb = Fb::new();
        let core = func.sig.core();
        let spills = self.l.lang_core(&core)?.spill.len();
        let ps: Vec<String> = core
            .params
            .iter()
            .map(|v| {
                let t = self.ty(v);
                fb.param(t)
            })
            .collect();
        fb.results = core.results.iter().map(|v| self.ty(v)).collect();
        let sp0 = fb.local("i32");
        let tsp0 = fb.local("i32");
        fb.op(format!("(local.set {sp0} (call $sp))"));
        fb.op(format!("(local.set {tsp0} (call $tsp))"));
        let mut body = Fb::new();
        std::mem::swap(&mut body.locals, &mut fb.locals);
        body.n = 100;
        let mut at = 0;
        let mut args = Vec::new();
        let mut writeback = Vec::new();
        for p in &func.sig.params {
            let n = p.wire.len();
            let ins = &ps[at..at + n];
            let out = self.ser(&mut body, &p.repr, ins)?;
            if let Kind::View {
                mutable: true,
                lend: Lend::Gc,
                ..
            } = &p.repr.kind
            {
                writeback.push((ins[0].clone(), out[0].clone(), p.wire[0].clone()));
            }
            args.extend(out);
            at += n;
        }
        for a in &args {
            body.op(format!("local.get {a}"));
        }
        body.op(format!("call ${glue}"));
        let mut gres = Vec::new();
        for r in &func.sig.results {
            gres.extend(self.f.jsw(&r.repr)?.iter().map(|j| body.local(j.wat())));
        }
        if let Some(a) = area {
            body.op(format!("local.set {}", gres[a.direct]));
            for (j, vt, off) in &a.slots {
                body.op(format!(
                    "(local.set {} ({vt}.load offset={} (i32.const 0)))",
                    gres[*j],
                    a.base + off
                ));
            }
        } else {
            for g in gres.iter().rev() {
                body.op(format!("local.set {g}"));
            }
        }
        for (arr, p, ty) in writeback {
            let h = self.writeback_fn(&ty)?;
            body.op(format!("(call {h} (local.get {arr}) (local.get {p}))"));
        }
        let mut at = 0;
        let mut results = Vec::new();
        for r in &func.sig.results {
            let n = self.f.jsw(&r.repr)?.len();
            results.extend(self.de(&mut body, &r.repr, &gres[at..at + n])?);
            at += n;
        }
        // Locals set inside the handler block aren't initialized after it,
        // so the results are held nullable and narrowed on return.
        let rlocals: Vec<(String, bool)> = core
            .results
            .iter()
            .map(|v| {
                let t = self.loose(v);
                let narrow = matches!(v, ValType::Ref(r) if !r.nullable);
                (body.local(t), narrow)
            })
            .collect();
        for ((l, _), r) in rlocals.iter().zip(&results) {
            body.op(format!("(local.set {l} (local.get {r}))"));
        }
        fb.locals = body.locals;
        let restore = format!("(call $restore (local.get {sp0}) (local.get {tsp0}))");
        match self.l.profile.eh {
            Eh::Modern => {
                let exn = fb.local("exnref");
                fb.op("(block $done");
                fb.op(format!("(local.set {exn} (block $catch (result exnref) (try_table (catch_all_ref $catch)"));
                fb.code
                    .extend(body.code.into_iter().map(|c| format!("  {c}")));
                fb.op(") (br $done)))");
                fb.op(&restore);
                fb.op(format!("(throw_ref (local.get {exn})))"));
            }
            Eh::Legacy => {
                fb.op("try");
                fb.code
                    .extend(body.code.into_iter().map(|c| format!("  {c}")));
                fb.op("catch_all");
                fb.op(format!("  {restore}"));
                fb.op("  rethrow 0");
                fb.op("end");
            }
        }
        fb.op(&restore);
        // `results = single` (§12): slots 1.. go to the spill, in order.
        let at = rlocals.len() - spills;
        if spills > 0 {
            fb.results.truncate(at);
            fb.op("(call $spill_check)");
            for (i, (l, _)) in rlocals[at..].iter().enumerate() {
                let vt = spill_name(&core.results[at + i]).expect("a spill type");
                fb.op(format!("(call $push_{vt} (local.get {l}))"));
            }
        }
        for (l, narrow) in &rlocals[..at] {
            fb.op(if *narrow {
                format!("(ref.as_non_null (local.get {l}))")
            } else {
                format!("local.get {l}")
            });
        }
        self.funcs
            .push(fb.finish(&format!("${export} (export \"{export}\")")));
        Ok(())
    }

    /// The return area of a GC import's glue, over its JS wire results.
    pub fn glue_area(&mut self, func: &Func<'_>) -> Result<Option<RetArea>> {
        let mut gout = Vec::new();
        for r in &func.sig.results {
            gout.extend(self.f.jsw(&r.repr)?.iter().map(|j| j.wat()));
        }
        Ok(self.ret_area(&gout))
    }

    /// A multi-value result from JS costs an iterated array, so a JS
    /// import's extra numeric results return through the scratch memory's
    /// first `RET_AREA` bytes instead, which `glue` writes just before it
    /// returns its one direct result. At most one result may be a
    /// reference, the direct one.
    pub fn ret_area<S: AsRef<str>>(&mut self, results: &[S]) -> Option<RetArea> {
        if results.len() < 2 {
            return None;
        }
        let base = self.ret_base();
        let num = |t: &str| matches!(t, "i32" | "i64" | "f32" | "f64");
        let refs: Vec<usize> = (0..results.len())
            .filter(|&j| !num(results[j].as_ref()))
            .collect();
        if refs.len() > 1 || (results.len() - 1) * 8 > RET_AREA as usize {
            return None;
        }
        let direct = refs.first().copied().unwrap_or(0);
        let slots = (0..results.len())
            .filter(|&j| j != direct)
            .enumerate()
            .map(|(k, j)| (j, results[j].as_ref().to_string(), k as u32 * 8))
            .collect();
        Some(RetArea {
            direct,
            base,
            slots,
        })
    }

    /// Scratch starts with its header, the stack pointers JS reads through
    /// a typed view (a `WebAssembly.Global` costs ~10 ns an access), past
    /// the spill's numbers.
    fn hdr(&self) -> u32 {
        if self.l.profile.results == Results::Single {
            SPILL_NUMBERS * 8
        } else {
            0
        }
    }

    fn ret_base(&self) -> u32 {
        self.hdr() + 8
    }

    /// A pass-through for a linear import with multi-value results, over
    /// the glue function `glue` and its return area.
    pub fn ret_shim(&mut self, export: &str, glue: &str, ty: &FuncType, a: &RetArea) {
        let ps: Vec<String> = ty.params.iter().map(|v| self.ty(v)).collect();
        let rs: Vec<String> = ty.results.iter().map(|v| self.ty(v)).collect();
        let mut imp = format!("  (import \"{GLUE}\" \"{glue}\" (func ${glue}");
        if !ps.is_empty() {
            let _ = write!(imp, " (param {})", ps.join(" "));
        }
        let _ = write!(imp, " (result {})))", rs[a.direct]);
        self.imports.push(imp);
        let mut fb = Fb::new();
        let args: Vec<String> = ps.iter().map(|t| fb.param(t.clone())).collect();
        fb.results = rs.clone();
        let d = fb.local(rs[a.direct].clone());
        let call: String = args.iter().map(|a| format!(" (local.get {a})")).collect();
        fb.op(format!("(local.set {d} (call ${glue}{call}))"));
        for (j, _) in rs.iter().enumerate() {
            if j == a.direct {
                fb.op(format!("local.get {d}"));
            } else {
                let (_, vt, off) = a.slots.iter().find(|s| s.0 == j).unwrap();
                fb.op(format!("({vt}.load offset={} (i32.const 0))", a.base + off));
            }
        }
        self.funcs
            .push(fb.finish(&format!("${export} (export \"{export}\")")));
    }

    /// `throws = status` (§15): calls `inner`, of the glue's type `core`,
    /// and reports what it throws as the leading status. A JS exception is
    /// `code` (`E`'s with `throws E`), kept for `("tw:err", "get:")` and
    /// `("tw:err", E)`; a foreign Wasm exception is status 2, kept by
    /// reference for `("tw:err", "set:")`. Every other result is zero or
    /// null then. Under `results = single` the status is slot 0, so
    /// `inner`'s own slot 0 goes to the spill ahead of the slots it
    /// spilled, and the spill is checked before the call, which faults
    /// rather than report.
    pub fn status(&mut self, export: &str, inner: &Inner, core: &LangCore, code: i32) {
        let ps: Vec<String> = core.ty.params.iter().map(|v| self.ty(v)).collect();
        let callee = match inner {
            Inner::Own(f) => format!("${f}"),
            Inner::Glue(g) => {
                let rs: Vec<String> = core.ty.results.iter().map(|v| self.ty(v)).collect();
                let mut imp = format!("  (import \"{GLUE}\" \"{g}\" (func ${g}");
                if !ps.is_empty() {
                    let _ = write!(imp, " (param {})", ps.join(" "));
                }
                if !rs.is_empty() {
                    let _ = write!(imp, " (result {})", rs.join(" "));
                }
                imp.push_str("))");
                self.imports.push(imp);
                format!("${g}")
            }
        };
        let single = self.l.profile.results == Results::Single;
        // Under `refs = index` a spilled reference is a slot (§12): the
        // inner call's spill is already, and its slot 0 goes into one.
        let index = single && self.l.profile.refs == Refs::Index;
        let mut fb = Fb::new();
        let args: Vec<String> = ps.iter().map(|t| fb.param(t.clone())).collect();
        let n0 = core.ty.results.len();
        let all: Vec<ValType> = core
            .ty
            .results
            .iter()
            .chain(&core.spill)
            .map(ValType::nullable)
            .enumerate()
            .map(|(i, v)| {
                if index && i >= n0 && v.is_ref() {
                    ValType::I32
                } else {
                    v
                }
            })
            .collect();
        let rs: Vec<String> = all
            .iter()
            .map(|v| {
                let t = self.ty(v);
                fb.local(t)
            })
            .collect();
        fb.results.push("i32".into());
        if !single {
            fb.results.extend(all.iter().map(|v| self.ty(v)));
        }
        let results = |fb: &mut Fb, st: i32, vals: &[String]| {
            if single {
                for (v, t) in vals.iter().zip(&all) {
                    if index && t.is_ref() {
                        fb.op(format!("(call $push_i32 (call $tput {v}))"));
                    } else {
                        let vt = spill_name(t).expect("a spill type");
                        fb.op(format!("(call $push_{vt} {v})"));
                    }
                }
                fb.op(format!("(i32.const {st})"));
            } else {
                fb.op(format!("(i32.const {st})"));
                for v in vals {
                    fb.op(v.clone());
                }
            }
        };
        let zeros: Vec<String> = all.iter().map(|v| self.zero(v)).collect();
        // A terminated module reports nothing: it traps where it would
        // have thrown, as wasm-bindgen's catch handlers do.
        let guard = |fb: &mut Fb| {
            fb.op("(if (call $terminated) (then unreachable))");
        };
        if single {
            fb.op("(call $spill_check)");
        }
        fb.op("(block $ok");
        fb.op("(block $foreign (result exnref)");
        fb.op("(block $caught (result externref exnref)");
        fb.op("(try_table (catch_ref $js $caught) (catch_all_ref $foreign)");
        for a in &args {
            fb.op(format!("  local.get {a}"));
        }
        fb.op(format!("  call {callee}"));
        for l in rs[..core.ty.results.len()].iter().rev() {
            fb.op(format!("  local.set {l}"));
        }
        fb.op(") (br $ok))");
        fb.op("(global.set $exnref) (global.set $exn)");
        guard(&mut fb);
        results(&mut fb, code, &zeros);
        fb.op("(return))");
        fb.op("(global.set $exnref) (global.set $exn (ref.null extern))");
        guard(&mut fb);
        results(&mut fb, protocol::STATUS_EXCEPTION, &zeros);
        fb.op("(return))");
        for (i, v) in all[n0..].iter().enumerate() {
            let vt = spill_name(v).expect("a spill type");
            let l = &rs[n0 + i];
            fb.op(format!("(local.set {l} (call $pop_{vt}))"));
        }
        let vals: Vec<String> = rs.iter().map(|l| format!("(local.get {l})")).collect();
        results(&mut fb, protocol::STATUS_OK, &vals);
        self.funcs
            .push(fb.finish(&format!("${export} (export \"{export}\")")));
    }

    /// The zero of a value type: `0`, or a nullable reference's null.
    fn zero(&mut self, v: &ValType) -> String {
        match v {
            ValType::Ref(r) => {
                let heap = match &r.heap {
                    Heap::Extern => "extern".to_string(),
                    Heap::Any => "any".to_string(),
                    Heap::Def(d) => self.def(d),
                };
                format!("(ref.null {heap})")
            }
            v => format!("({v}.const 0)"),
        }
    }

    /// The bridge module's side of an entry, `e{slot}`, over the language
    /// export in `entries` slot `slot`: it translates GC positions out of
    /// and into scratch, and drains the spill. `guard`ed, it also saves its
    /// caller's error unit in its locals and throws a pending error in
    /// place of the results (§15), and checks the spill on the way in and
    /// out and resets it on the way out of a throw (§12); otherwise its
    /// root does, and a pending error comes back as zero results.
    pub fn entry(&mut self, sig: &Signature, guard: bool) -> Result<usize> {
        let lang = self.l.lang_core(&sig.core())?;
        let slot = self.entry_slot(&self.l.lang_ty(&lang.ty));
        let single = self.l.profile.results == Results::Single;
        let pending = crate::pending(self.l.profile, sig);
        let index = self.l.profile.refs == Refs::Index;
        let mut fb = Fb::new();
        let mut body = Vec::new();
        let mut args = Vec::new();
        for p in &sig.params {
            let ins: Vec<String> = self
                .f
                .jsw(&p.repr)?
                .iter()
                .map(|j| fb.param(j.wat().to_string()))
                .collect();
            let n = fb.code.len();
            args.extend(self.de(&mut fb, &p.repr, &ins)?);
            body.extend(fb.code.drain(n..));
        }
        for r in &sig.results {
            fb.results
                .extend(self.f.jsw(&r.repr)?.iter().map(|j| j.wat().to_string()));
        }
        debug_assert_eq!(args.len(), lang.ty.params.len());
        for (a, v) in args.iter().zip(&lang.ty.params) {
            let get = format!("(local.get {a})");
            body.push(if index { self.write_slot(v, &get) } else { get });
        }
        body.push(format!(
            "(call_indirect $entries (type $ft{slot}) (i32.const {slot}))"
        ));
        let ls: Vec<String> = lang
            .ty
            .results
            .iter()
            .map(|v| {
                let t = self.ty(&self.l.lang_val(v));
                fb.local(t)
            })
            .collect();
        for l in ls.iter().rev() {
            body.push(format!("local.set {l}"));
        }
        // Under `refs = index` the result slots are the bridge's, so they're
        // freed, a pending error's ignored ones too (§13).
        let mut res = Vec::new();
        let mut taken = Vec::new();
        for (l, v) in ls.iter().zip(&lang.ty.results) {
            if index && self.l.lang_val(v) != *v {
                let t = self.ty(&ValType::nullable(v));
                let n = fb.local(t);
                body.push(format!("(local.set {n} (call $ttake (local.get {l})))"));
                taken.push((res.len(), v.clone()));
                res.push(n);
            } else {
                res.push(l.clone());
            }
        }
        // A pending error comes back with results the bridge ignores, and
        // no spill.
        if pending {
            if guard {
                body.push("(if (global.get $pending) (then (call $pending_throw)))".into());
            } else {
                let zeros: Vec<String> = fb
                    .results
                    .iter()
                    .map(|t| match t.as_str() {
                        "externref" => "(ref.null extern)".to_string(),
                        t => format!("({t}.const 0)"),
                    })
                    .collect();
                body.push(format!(
                    "(if (global.get $pending) (then {} (return)))",
                    zeros.join(" ")
                ));
            }
        }
        for (k, v) in taken {
            if matches!(&v, ValType::Ref(r) if !r.nullable) {
                let t = self.ty(&v);
                let n = fb.local(t);
                body.push(format!(
                    "(local.set {n} (ref.as_non_null (local.get {})))",
                    res[k]
                ));
                res[k] = n;
            }
        }
        for v in &lang.spill {
            let vt = spill_name(v).expect("a spill type");
            let t = self.ty(v);
            let l = fb.local(t);
            if index && v.is_ref() {
                body.push("(call $ttake (call $pop_i32))".into());
            } else {
                body.push(format!("(call $pop_{vt})"));
            }
            if matches!(v, ValType::Ref(r) if !r.nullable) {
                body.push("ref.as_non_null".into());
            }
            body.push(format!("local.set {l}"));
            res.push(l);
        }
        // The spill is empty on the way out (§12), drained or not.
        if !lang.spill.is_empty() || (guard && single) {
            body.push("(call $spill_check)".into());
        }
        let mut at = 0;
        let mut outs = Vec::new();
        for r in &sig.results {
            let n = self.wire(&r.repr)?.len();
            let ins = res[at..at + n].to_vec();
            let k = fb.code.len();
            outs.extend(self.ser(&mut fb, &r.repr, &ins)?);
            body.extend(fb.code.drain(k..));
            at += n;
        }
        let unit = guard && pending;
        if guard && (single || unit) {
            if single {
                fb.op("(call $spill_check)");
            }
            let restore = if unit {
                self.unit_save(&mut fb)
            } else {
                String::new()
            };
            let mut cleanup = vec![DEPTH_OUT];
            if single {
                cleanup.push("(call $spill_reset)");
            }
            cleanup.push(&restore);
            fb.op(DEPTH_IN);
            self.guarded(&mut fb, body, cleanup.join(" ").trim());
            fb.op(DEPTH_OUT);
            if unit {
                fb.op(&restore);
            }
        } else {
            fb.code.extend(body);
        }
        for o in outs {
            fb.op(format!("local.get {o}"));
        }
        self.funcs
            .push(fb.finish(&format!("$e{slot} (export \"e{slot}\")")));
        Ok(slot)
    }

    /// A sync entry's unit push (§15), into its own locals: a sync call
    /// can't suspend, so it returns to its caller before any other entry
    /// does. Only a unit that isn't clear is saved, and one that's left
    /// set put back. Returns the restore.
    fn unit_save(&mut self, fb: &mut Fb) -> String {
        let fields = self.unit_fields();
        // `pending` is set with either error field, and `exnref` with `exn`.
        let dirty = match self.l.profile.throws {
            Throws::Status => {
                "(i32.or (global.get $pending) (i32.eqz (ref.is_null (global.get $exnref))))"
            }
            _ => "(global.get $pending)",
        };
        let saved = fb.local("i32");
        let pd = fb.local("i32");
        let mut save = format!(
            "(if {dirty} (then (local.set {saved} (i32.const 1)) (local.set {pd} (global.get $pending))"
        );
        let mut restore = format!(
            "(if (i32.or (local.get {saved}) {dirty}) (then (global.set $pending (local.get {pd}))"
        );
        for (g, t) in fields {
            let l = fb.local(t);
            let _ = write!(save, " (local.set {l} (global.get ${g}))");
            let _ = write!(restore, " (global.set ${g} (local.get {l}))");
        }
        save.push_str(" (call $unit_clear)))");
        restore.push_str("))");
        fb.op(save);
        restore
    }

    /// `body`, with `cleanup` run before what it throws is rethrown.
    fn guarded(&mut self, fb: &mut Fb, body: Vec<String>, cleanup: &str) {
        match self.l.profile.eh {
            Eh::Modern => {
                let exn = fb.local("exnref");
                fb.op("(block $done");
                fb.op(format!(
                    "(local.set {exn} (block $catch (result exnref) (try_table (catch_all_ref $catch)"
                ));
                fb.code.extend(body.into_iter().map(|c| format!("  {c}")));
                fb.op(") (br $done)))");
                fb.op(cleanup);
                fb.op(format!("(throw_ref (local.get {exn})))"));
            }
            Eh::Legacy => {
                fb.op("try");
                fb.code.extend(body.into_iter().map(|c| format!("  {c}")));
                fb.op("catch_all");
                fb.op(format!("  {cleanup}"));
                fb.op("  rethrow 0");
                fb.op("end");
            }
        }
    }

    /// A slot in the `entries` table for a language export of type `core`.
    pub fn entry_slot(&mut self, core: &FuncType) -> usize {
        let ft = format!("(func{})", self.sig_text(core));
        self.entries.push(ft);
        self.entries.len() - 1
    }

    fn use_jspi(&mut self) {
        if self.jspi {
            return;
        }
        self.jspi = true;
        self.imports.push(format!(
            "  (import \"{GLUE}\" \"wait\" (func $wait (result i32)))"
        ));
        self.imports.push(format!(
            "  (import \"{GLUE}\" \"stash\" (func $stash (param i32 i32 i32 i32) (result externref)))"
        ));
        self.imports.push(format!(
            "  (import \"{GLUE}\" \"unstash\" (func $unstash (param externref)))"
        ));
        self.imports
            .push(format!("  (import \"{GLUE}\" \"abandon\" (func $abandon))"));
        if self.l.profile.stack == Stack::Bridge {
            self.imports
                .push(format!("  (import \"{GLUE}\" \"rest\" (func $rest))"));
        }
    }

    /// The suspending `tw:future` import `export` (§16): `prep`, of type
    /// `ty`, returns the result, or `PARKED` once it has parked the
    /// suspension, and then the wrapper suspends in `$parked`. `prep` is a
    /// glue import, or with `local` a bridge function already.
    pub fn suspender(&mut self, export: &str, prep: &str, local: bool, ty: &FuncType) {
        self.use_jspi();
        let ps: Vec<String> = ty.params.iter().map(|v| self.ty(v)).collect();
        if !local {
            let mut imp = format!("  (import \"{GLUE}\" \"{prep}\" (func ${prep}");
            if !ps.is_empty() {
                let _ = write!(imp, " (param {})", ps.join(" "));
            }
            imp.push_str(" (result i32)))");
            self.imports.push(imp);
        }
        let mut fb = Fb::new();
        let args: String = ps
            .into_iter()
            .map(|t| format!(" (local.get {})", fb.param(t)))
            .collect();
        fb.results = vec!["i32".into()];
        let r = fb.local("i32");
        fb.op(format!("(local.set {r} (call ${prep}{args}))"));
        fb.op(format!(
            "(if (i32.eq (local.get {r}) (i32.const {PARKED})) (then (local.set {r} (call $parked))))"
        ));
        fb.op(format!("local.get {r}"));
        self.funcs
            .push(fb.finish(&format!("${export} (export \"{export}\")")));
    }

    /// The root of a call through `WebAssembly.promising` (§16), `p{k}`:
    /// it records the scratch base the stack's suspensions keep, pushes its
    /// caller's error unit (§15), drains the spill and throws a pending
    /// error itself, since the JS call returns at the first suspension, and empties scratch on the way out
    /// of a stack that suspended, which then runs alone from the event
    /// loop. It calls the GC entry `e{gc}`, or else the language export in
    /// `entries` slot `slot` directly. Returns `k`.
    pub fn root(&mut self, sig: &Signature, gc: Option<usize>, slot: usize) -> Result<usize> {
        self.use_jspi();
        let k = self.roots;
        self.roots += 1;
        let mut fb = Fb::new();
        let (ins, outs): (Vec<String>, Vec<String>) = if gc.is_some() {
            let mut ins = Vec::new();
            for p in &sig.params {
                ins.extend(self.f.jsw(&p.repr)?.iter().map(|j| j.wat().to_string()));
            }
            let mut outs = Vec::new();
            for r in &sig.results {
                outs.extend(self.f.jsw(&r.repr)?.iter().map(|j| j.wat().to_string()));
            }
            (ins, outs)
        } else {
            let core = self.l.lang_core(&sig.core())?.ty;
            // `x{slot}`'s, which a pending error leaves null.
            let nullable =
                self.l.profile.refs == Refs::Index && crate::pending(self.l.profile, sig);
            (
                core.params.iter().map(|v| self.ty(v)).collect(),
                core.results
                    .iter()
                    .map(|v| {
                        if nullable {
                            self.ty(&ValType::nullable(v))
                        } else {
                            self.ty(v)
                        }
                    })
                    .collect(),
            )
        };
        let args: String = ins
            .into_iter()
            .map(|t| format!(" (local.get {})", fb.param(t)))
            .collect();
        let call = match gc {
            Some(n) => format!("(call $e{n}{args})"),
            None if self.l.profile.refs == Refs::Index => format!("(call $x{slot}{args})"),
            None => format!("(call_indirect $entries (type $ft{slot}){args} (i32.const {slot}))"),
        };
        let rs: Vec<String> = outs.iter().map(|t| fb.local(t.clone())).collect();
        fb.results = outs;
        let single = self.l.profile.results == Results::Single;
        let pending = crate::pending(self.l.profile, sig);
        fb.op("(global.set $base (call $sp))");
        fb.op("(global.set $tbase (call $tsp))");
        fb.op("(global.set $suspended (i32.const 0))");
        if single {
            fb.op("(call $spill_check)");
        }
        // The root pushes its caller's unit (§15); `$leave` and `$parked`
        // put it back.
        if self.l.profile.throws != Throws::Tag {
            fb.op("(call $unit_push)");
        }
        let mut body = vec![call];
        for r in rs.iter().rev() {
            body.push(format!("local.set {r}"));
        }
        if pending {
            body.push("(if (global.get $pending) (then (call $pending_throw)))".into());
        }
        let counted = single || self.l.profile.throws != Throws::Tag;
        let mut leave = Vec::new();
        if counted {
            leave.push(DEPTH_OUT);
            fb.op(DEPTH_IN);
        }
        leave.push("(call $leave)");
        if single {
            leave.push("(call $spill_reset)");
        }
        self.guarded(&mut fb, body, &leave.join(" "));
        if counted {
            fb.op(DEPTH_OUT);
        }
        fb.op("(call $leave)");
        if single {
            fb.op("(call $spill_check)");
        }
        for r in rs {
            fb.op(format!("local.get {r}"));
        }
        self.funcs
            .push(fb.finish(&format!("$p{k} (export \"p{k}\")")));
        Ok(k)
    }

    /// The conversions of a GC value held externalized in the language's
    /// table (§10): `c{i}` reads it into its glue wire in scratch, `d{i}`
    /// translates its glue wire back and externalizes it.
    pub fn conv(&mut self, i: usize, r: &Repr) -> Result<()> {
        let wire = self.wire(r)?;
        let loose = self.loose(&wire[0]);
        let jsw: Vec<String> = self.f.jsw(r)?.iter().map(|j| j.wat().to_string()).collect();

        let mut fb = Fb::new();
        let p = fb.param("externref".into());
        fb.results = jsw.clone();
        let x = fb.local(loose.clone());
        fb.op(format!(
            "(local.set {x} (ref.cast {loose} (any.convert_extern (local.get {p}))))"
        ));
        for o in self.ser(&mut fb, r, &[x])? {
            fb.op(format!("local.get {o}"));
        }
        self.funcs
            .push(fb.finish(&format!("$c{i} (export \"c{i}\")")));

        let mut fb = Fb::new();
        let ins: Vec<String> = jsw.into_iter().map(|t| fb.param(t)).collect();
        fb.results = vec!["externref".into()];
        let out = self.de(&mut fb, r, &ins)?;
        fb.op(format!("(extern.convert_any (local.get {}))", out[0]));
        self.funcs
            .push(fb.finish(&format!("$d{i} (export \"d{i}\")")));
        Ok(())
    }

    /// Copies a `*mut T[]`'s scratch bytes back into its GC array (§11).
    fn writeback_fn(&mut self, ty: &ValType) -> Result<String> {
        let key = format!("wb {ty}");
        let ty = ty.clone();
        self.helper(key, move |w, name| {
            let d = w.def_of(&ty);
            let ValType::Ref(rt) = &ty else { unreachable!() };
            let Heap::Def(def) = &rt.heap else { unreachable!() };
            let Def::Array(unit) = &**def else { unreachable!() };
            let size = storage_size(unit);
            let ld = match unit {
                Storage::I8 => "i32.load8_u",
                Storage::I16 => "i32.load16_u",
                Storage::Val(ValType::I32) => "i32.load",
                Storage::Val(ValType::I64) => "i64.load",
                Storage::Val(ValType::F32) => "f32.load",
                Storage::Val(ValType::F64) => "f64.load",
                _ => return unsupported("a reference `vec`"),
            };
            let mut fb = Fb::new();
            let lt = w.loose(&ty);
            let a = fb.param(lt);
            let p = fb.param("i32".into());
            let i = fb.local("i32");
            let n = fb.local("i32");
            fb.op(format!("(if (ref.is_null (local.get {a})) (then (return)))"));
            fb.op(format!("(local.set {n} (array.len (local.get {a})))"));
            fb.op(format!(
                "(block $b (loop $l (br_if $b (i32.ge_u (local.get {i}) (local.get {n}))) (array.set {d} (local.get {a}) (local.get {i}) ({ld} (i32.add (local.get {p}) (i32.mul (local.get {i}) (i32.const {size}))))) (local.set {i} (i32.add (local.get {i}) (i32.const 1))) (br $l)))"
            ));
            Ok(fb.finish(name))
        })
    }

    /// A `tw` constant (§13) as a bridge function over the JS value, which
    /// the glue passes as an immutable global: a Wasm to Wasm call.
    pub fn constant(&mut self, name: &str) -> String {
        if self
            .memo
            .insert(format!("{}{name}", protocol::CONST), name.into())
            .is_some()
        {
            return name.to_string();
        }
        self.imports.push(format!(
            "  (import \"{GLUE}\" \"{name}\" (global ${name} externref))"
        ));
        self.funcs.push(format!(
            "  (func (export \"{name}\") (result externref) (global.get ${name}))"
        ));
        name.to_string()
    }

    /// Under `refs = index` (§13), the language's side of `inner`, whose
    /// bridge type is `ty`: it reads each reference argument from its slot,
    /// which the language keeps, and puts each reference result in a new
    /// slot, which the language owns. `inner` is a bridge function, or with
    /// `glue` a glue function it imports.
    pub fn index_import(&mut self, export: &str, inner: &str, glue: bool, ty: &FuncType) {
        if glue {
            let mut imp = format!("  (import \"{GLUE}\" \"{inner}\" (func ${inner}");
            imp.push_str(&self.sig_text(ty));
            imp.push_str("))");
            self.imports.push(imp);
        }
        let mut fb = Fb::new();
        let mut args = String::new();
        for v in &ty.params {
            let p = fb.param(self.ty(&self.l.lang_val(v)));
            let _ = write!(args, " {}", self.read_slot(v, &format!("(local.get {p})")));
        }
        fb.results = ty
            .results
            .iter()
            .map(|v| self.ty(&self.l.lang_val(v)))
            .collect();
        let rs: Vec<String> = ty
            .results
            .iter()
            .map(|v| {
                let t = self.ty(v);
                fb.local(t)
            })
            .collect();
        fb.op(format!("(call ${inner}{args})"));
        for r in rs.iter().rev() {
            fb.op(format!("local.set {r}"));
        }
        for (r, v) in rs.iter().zip(&ty.results) {
            fb.op(self.write_slot(v, &format!("(local.get {r})")));
        }
        self.funcs
            .push(fb.finish(&format!("${export} (export \"{export}\")")));
    }

    /// Under `refs = index`, `x{slot}`: JS calls it with the bridge type
    /// `ty` of the language export in `entries` slot `slot`. It puts each
    /// reference argument in a new slot, which the language owns, and takes
    /// each reference result out of its slot.
    /// With `nullable`, a reference result may be null: a pending error's,
    /// which the root throws (§15).
    pub fn index_entry(&mut self, slot: usize, ty: &FuncType, nullable: bool) {
        let ty = &if nullable {
            FuncType {
                params: ty.params.clone(),
                results: ty.results.iter().map(ValType::nullable).collect(),
            }
        } else {
            ty.clone()
        };
        let mut fb = Fb::new();
        let mut args = String::new();
        for v in &ty.params {
            let t = self.ty(v);
            let p = fb.param(t);
            let _ = write!(args, " {}", self.write_slot(v, &format!("(local.get {p})")));
        }
        fb.results = ty.results.iter().map(|v| self.ty(v)).collect();
        let rs: Vec<String> = ty
            .results
            .iter()
            .map(|v| {
                let t = self.ty(&self.l.lang_val(v));
                fb.local(t)
            })
            .collect();
        fb.op(format!(
            "(call_indirect $entries (type $ft{slot}){args} (i32.const {slot}))"
        ));
        for r in rs.iter().rev() {
            fb.op(format!("local.set {r}"));
        }
        for (r, v) in rs.iter().zip(&ty.results) {
            fb.op(self.take_slot(v, &format!("(local.get {r})")));
        }
        self.funcs
            .push(fb.finish(&format!("$x{slot} (export \"x{slot}\")")));
    }

    /// A value of bridge type `v` read from the language's `at`.
    fn read_slot(&mut self, v: &ValType, at: &str) -> String {
        match v {
            ValType::Ref(r) if r.heap == Heap::Extern => {
                let get = format!("(table.get $tw {at})");
                if r.nullable {
                    get
                } else {
                    format!("(ref.as_non_null {get})")
                }
            }
            _ => at.to_string(),
        }
    }

    /// A value of bridge type `v` at `at`, as the language receives it.
    fn write_slot(&mut self, v: &ValType, at: &str) -> String {
        match v {
            ValType::Ref(r) if r.heap == Heap::Extern => format!("(call $tput {at})"),
            _ => at.to_string(),
        }
    }

    /// A value of bridge type `v` the language hands over at `at`.
    fn take_slot(&mut self, v: &ValType, at: &str) -> String {
        match v {
            ValType::Ref(r) if r.heap == Heap::Extern => {
                let take = format!("(call $ttake {at})");
                if r.nullable {
                    take
                } else {
                    format!("(ref.as_non_null {take})")
                }
            }
            _ => at.to_string(),
        }
    }

    fn sig_text(&mut self, ty: &FuncType) -> String {
        let mut s = String::new();
        if !ty.params.is_empty() {
            let ps: Vec<String> = ty.params.iter().map(|v| self.ty(v)).collect();
            let _ = write!(s, " (param {})", ps.join(" "));
        }
        if !ty.results.is_empty() {
            let rs: Vec<String> = ty.results.iter().map(|v| self.ty(v)).collect();
            let _ = write!(s, " (result {})", rs.join(" "));
        }
        s
    }

    /// The globals of an entry's unit (§15) other than `pending`, which is
    /// set when either error field is: the error set, as a thunk making it
    /// (`pval`) or under `throws = status` the exception itself (`pref`),
    /// and the exception the last nonzero status kept, as its JS value
    /// (`exn`, null for a foreign one) and as thrown (`exnref`).
    fn unit_fields(&self) -> Vec<(&'static str, &'static str)> {
        match self.l.profile.throws {
            Throws::Tag => Vec::new(),
            Throws::Js => vec![("pval", "externref")],
            Throws::Status => vec![
                ("pval", "externref"),
                ("exn", "externref"),
                ("pref", "exnref"),
                ("exnref", "exnref"),
            ],
        }
    }

    /// The entry unit (§15): every entry pushes its caller's and starts
    /// clear, and the caller's comes back when control does. The stack
    /// holds each type's fields in its own table, a frame of `n` slots.
    fn unit(&self) -> String {
        let fields = self.unit_fields();
        let mut s = String::from("  (global $pending (mut i32) (i32.const 0))\n");
        let null = |t: &str| match t {
            "exnref" => "(ref.null exn)",
            _ => "(ref.null extern)",
        };
        for (g, t) in &fields {
            let _ = writeln!(s, "  (global ${g} (mut {t}) {})", null(t));
        }
        let tables: Vec<(&str, Vec<&str>)> = ["externref", "exnref"]
            .into_iter()
            .map(|t| (t, fields.iter().filter(|f| f.1 == t).map(|f| f.0).collect()))
            .filter(|(_, gs): &(&str, Vec<&str>)| !gs.is_empty())
            .collect();
        for (t, _) in &tables {
            let _ = writeln!(s, "  (table $u_{t} 0 {t})");
        }
        s.push_str("  (global $usp (mut i32) (i32.const 0))\n");
        let _ = write!(
            s,
            "  (func $unit_clear\n    (global.set $pending (i32.const 0))"
        );
        for (g, t) in &fields {
            let _ = write!(s, "\n    (global.set ${g} {})", null(t));
        }
        s.push_str(")\n");
        let at = |n: usize, j: usize| {
            format!("(i32.add (i32.mul (global.get $usp) (i32.const {n})) (i32.const {j}))")
        };
        s.push_str("  (func $unit_push");
        for (t, gs) in &tables {
            let n = gs.len();
            let _ = write!(
                s,
                "\n    (if (i32.gt_u (i32.mul (i32.add (global.get $usp) (i32.const 1)) (i32.const {n})) (table.size $u_{t}))\n      (then (drop (table.grow $u_{t} {} (i32.const {n})))))",
                null(t)
            );
            for (j, g) in gs.iter().enumerate() {
                let _ = write!(s, "\n    (table.set $u_{t} {} (global.get ${g}))", at(n, j));
            }
        }
        s.push_str("\n    (global.set $usp (i32.add (global.get $usp) (i32.const 1)))\n    (call $unit_clear))\n");
        // Back at the top level, no unit is saved: what's left is a trap's.
        s.push_str("  (func $unit_reset");
        for (t, _) in &tables {
            let _ = write!(
                s,
                "\n    (table.fill $u_{t} (i32.const 0) {} (table.size $u_{t}))",
                null(t)
            );
        }
        s.push_str("\n    (global.set $usp (i32.const 0))\n    (call $unit_clear))\n");
        s.push_str(
            "  (func $unit_pop\n    (global.set $usp (i32.sub (global.get $usp) (i32.const 1)))",
        );
        for (t, gs) in &tables {
            let n = gs.len();
            for (j, g) in gs.iter().enumerate() {
                let _ = write!(
                    s,
                    "\n    (global.set ${g} (table.get $u_{t} {i}))\n    (table.set $u_{t} {i} {})",
                    null(t),
                    i = at(n, j)
                );
            }
        }
        let set = match self.l.profile.throws {
            Throws::Status => {
                "(i32.eqz (i32.and (ref.is_null (global.get $pval)) (ref.is_null (global.get $pref))))"
            }
            _ => "(i32.eqz (ref.is_null (global.get $pval)))",
        };
        let _ = writeln!(s, "\n    (global.set $pending {set}))");
        // `set:E` sets a thunk, which makes the error when it's thrown.
        s.push_str("  (func (export \"pending_set\") (param $t externref)\n    (global.set $pval (local.get $t))");
        if self.l.profile.throws == Throws::Status {
            s.push_str("\n    (global.set $pref (ref.null exn))");
        }
        s.push_str("\n    (global.set $pending (i32.const 1)))\n");
        s.push_str("  (func $pending_throw");
        if self.l.profile.throws == Throws::Status {
            s.push_str("\n    (if (i32.eqz (ref.is_null (global.get $pref))) (then (throw_ref (global.get $pref))))");
        }
        s.push_str("\n    (call $throw_thunk (global.get $pval)))\n");
        if self.l.profile.throws == Throws::Status {
            s.push_str(RETHROW);
        }
        s
    }

    pub fn finish(mut self) -> String {
        let mut s = String::from("(module\n");
        let a16 = if self.js_string {
            Some(self.def(&Def::Array(Storage::I16)))
        } else {
            None
        };
        let defs = std::mem::take(&mut self.defs);
        let mut names: Vec<String> = Vec::new();
        for (i, d) in defs.iter().enumerate() {
            let body = match d {
                Def::Array(st) => format!("(array (mut {}))", self.storage_named(st, &defs)),
                Def::Struct(fs) => {
                    let fs: Vec<String> = fs
                        .iter()
                        .map(|f| format!("(field {})", self.storage_named(f, &defs)))
                        .collect();
                    format!("(struct {})", fs.join(" "))
                }
            };
            names.push(format!("  (type $d{i} {body})"));
        }
        for n in names {
            let _ = writeln!(s, "{n}");
        }
        for i in &self.imports {
            let _ = writeln!(s, "{i}");
        }
        if self.l.profile.results == Results::Single {
            let _ = writeln!(
                s,
                "  (import \"{GLUE}\" \"spill_fault\" (func $fault (param i32)))"
            );
        }
        if self.l.profile.throws != Throws::Tag {
            let _ = writeln!(
                s,
                "  (import \"{GLUE}\" \"throw_thunk\" (func $throw_thunk (param externref)))"
            );
        }
        if self.l.profile.throws == Throws::Status {
            let _ = writeln!(
                s,
                "  (import \"{GLUE}\" \"jstag\" (tag $js (param externref)))"
            );
            let _ = writeln!(
                s,
                "  (import \"{GLUE}\" \"terminated\" (func $terminated (result i32)))"
            );
        }
        if self.uncatchable {
            let _ = writeln!(
                s,
                "  (import \"{GLUE}\" \"throw_value\" (func $throw_value (param externref)))"
            );
        }
        if let Some(a) = &a16 {
            let _ = writeln!(s, "  (import \"wasm:js-string\" \"length\" (func $js_length (param externref) (result i32)))");
            let _ = writeln!(s, "  (import \"wasm:js-string\" \"fromCharCodeArray\" (func $js_from (param (ref null {a})) (param i32 i32) (result (ref extern))))");
            let _ = writeln!(s, "  (import \"wasm:js-string\" \"intoCharCodeArray\" (func $js_into (param externref) (param (ref null {a})) (param i32) (result i32)))");
        }
        for (i, ft) in self.entries.iter().enumerate() {
            let _ = writeln!(s, "  (type $ft{i} {ft})");
        }
        let single = self.l.profile.results == Results::Single;
        let hdr = self.hdr();
        let sp = (hdr + 8 + RET_AREA).to_le_bytes();
        let sp: String = sp.iter().map(|b| format!("\\{b:02x}")).collect();
        s.push_str(
            &RUNTIME
                .replace("{HDR}", &hdr.to_string())
                .replace("{SP}", &sp)
                .replace(
                    "{LIMIT}",
                    if self.table_alloc {
                        RECORDS_LIMIT
                    } else {
                        MEMORY_LIMIT
                    },
                )
                .replace(
                    "{SRESERVE}",
                    if self.table_alloc {
                        RECORDS_RESERVE
                    } else {
                        MEMORY_RESERVE
                    },
                ),
        );
        let checked = self.l.profile.validation != Validation::Off;
        let heap = protocol::DEFAULT_HEAP_BASE.to_string();
        s.push_str(
            &TABLE
                .replace("{STACK}", &protocol::DEFAULT_STACK_BASE.to_string())
                .replace("{CONST}", &protocol::DEFAULT_CONST_BASE.to_string())
                .replace("{HEAP}", &heap),
        );
        if self.table_alloc {
            // Checked, a free traps on a slot that isn't live, and on a range
            // running from below `heap_base` into it. A copy traps on a
            // destination that isn't the language's live slots.
            let copy = if checked {
                "\n    (if (i32.or (i32.lt_u (local.get $d) (i32.const {HEAP})) (i32.gt_u (local.get $d) (global.get $tcap))) (then unreachable))\n    (if (i32.gt_u (local.get $n) (i32.sub (global.get $tcap) (local.get $d))) (then unreachable))\n    (local.set $a (i32.add (global.get $rb) (i32.mul (local.get $d) (i32.const 12))))\n    (local.set $z (i32.add (local.get $a) (i32.mul (local.get $n) (i32.const 12))))\n    (block $ok (loop $c\n      (br_if $ok (i32.ge_u (local.get $a) (local.get $z)))\n      (if (i32.ne (i32.load (local.get $a)) (i32.const -1)) (then unreachable))\n      (local.set $a (i32.add (local.get $a) (i32.const 12)))\n      (br $c)))"
            } else {
                ""
            };
            let (low, live, one) = if checked {
                (
                    "\n        (if (i32.gt_u (local.get $n) (i32.sub (i32.const {HEAP}) (local.get $b))) (then unreachable))",
                    "    (local.set $a (i32.add (global.get $rb) (i32.mul (local.get $b) (i32.const 12))))\n    (local.set $z (i32.add (global.get $rb) (i32.mul (local.get $e) (i32.const 12))))\n    (block $ok (loop $c\n      (br_if $ok (i32.ge_u (local.get $a) (local.get $z)))\n      (if (i32.ne (i32.load (local.get $a)) (i32.const -1)) (then unreachable))\n      (local.set $a (i32.add (local.get $a) (i32.const 12)))\n      (br $c)))",
                    "\n        (if (i32.ne (i32.load (local.get $a)) (i32.const -1)) (then unreachable))",
                )
            } else {
                ("", "", "")
            };
            s.push_str(
                &ALLOC
                    .replace("{ALLOC_ONE}", ALLOC_ONE)
                    .replace("{FREE_ONE}", FREE_ONE)
                    .replace("{CLEAR}", CLEAR)
                    .replace("{CHECK_LOW}", low)
                    .replace("{CHECK_LIVE}", live)
                    .replace("{CHECK_ONE}", one)
                    .replace("{CHECK_COPY}", copy)
                    .replace("{HEAP}", &heap),
            );
        }
        if self.l.profile.refs == Refs::Index {
            for (c, k) in [("unit", 0), ("true", 2), ("false", 3)] {
                let _ = writeln!(
                    s,
                    "  (func (export \"{c}_slot\") (result i32) (i32.const {}))",
                    protocol::DEFAULT_CONST_BASE + k
                );
            }
        }
        if single {
            s.push_str(
                &SPILL
                    .replace("{STACK}", &protocol::DEFAULT_STACK_BASE.to_string())
                    .replace("{CONST}", &protocol::DEFAULT_CONST_BASE.to_string())
                    .replace("{NUMBERS}", &SPILL_NUMBERS.to_string()),
            );
            for (vt, store, load) in [
                ("i32", "i32.store", "i32.load"),
                ("i64", "i64.store", "i64.load"),
                ("f32", "f32.store", "f32.load"),
                ("f64", "f64.store", "f64.load"),
            ] {
                let _ = writeln!(s, "  (func $push_{vt} (export \"push_{vt}\") (param $v {vt}) ({store} (call $nslot) (local.get $v)))");
                let _ = writeln!(s, "  (func $pop_{vt} (export \"pop_{vt}\") (result {vt}) (local $v {vt}) (local.set $v ({load} (call $nnext))) (call $settle) (local.get $v))");
            }
            if self.l.profile.refs == Refs::Index {
                // A spilled reference is a slot on the numbers' stream (§12).
                s.push_str("  (func (export \"push_ref\") (param $v externref) (call $push_i32 (call $tput (local.get $v))))\n");
                s.push_str("  (func (export \"pop_ref\") (result externref) (call $ttake (call $pop_i32)))\n");
            }
        }
        if self.l.profile.throws != Throws::Tag {
            s.push_str(&self.unit());
        }
        // A throw out of an entry entered at depth `d` (§12, §15), which a
        // trap or an exception Wasm can't catch reaches without the entry's
        // own resets.
        let single = self.l.profile.results == Results::Single;
        let unit = self.l.profile.throws != Throws::Tag;
        // At depth 0 no entry is running, nor a resumed call, so a unit
        // left, or a resumed call's scratch, is a trap's.
        let counted = single || unit;
        if counted {
            s.push_str("  (global $depth (mut i32) (i32.const 0))\n");
            s.push_str("  (func (export \"depth\") (result i32) (global.get $depth))\n");
            s.push_str("  (func (export \"unwound\") (param $d i32)\n    (global.set $depth (local.get $d))");
            if single {
                s.push_str("\n    (call $spill_reset)");
            }
            let mut top = Vec::new();
            if unit {
                top.push("(call $unit_reset)".to_string());
            }
            if self.jspi {
                top.push(format!(
                    "(if (global.get $suspended) (then (call $restore (i32.const {}) (i32.const 0)) (global.set $suspended (i32.const 0))))",
                    self.hdr() + 8 + RET_AREA
                ));
            }
            if !top.is_empty() {
                let _ = write!(
                    s,
                    "\n    (if (i32.eqz (local.get $d)) (then {}))",
                    top.join(" ")
                );
            }
            s.push_str(")\n");
        }
        if self.allocn {
            s.push_str(ALLOCN);
        }
        if self.uncatchable {
            s.push_str(match self.l.profile.eh {
                Eh::Modern => RETHROW_UNCATCHABLE,
                Eh::Legacy => RETHROW_UNCATCHABLE_LEGACY,
            });
        }
        if self.jspi {
            // A suspension that can't suspend throws (a `SuspendError`
            // outside a promising call): its park comes off, and scratch
            // is put back, first.
            let (locals, wait) = match self.l.profile.eh {
                Eh::Modern => (" (local $e exnref)", "(block $ok\n      (local.set $e (block $thrown (result exnref)\n        (try_table (catch_all_ref $thrown) (local.set $r (call $wait)))\n        (br $ok)))\n      (call $abandon)\n      (call $unpark (local.get $k) (local.get $sp) (local.get $tsp)){ABANDON}\n      (throw_ref (local.get $e)))"),
                Eh::Legacy => ("", "try\n      (local.set $r (call $wait))\n    catch_all\n      (call $abandon)\n      (call $unpark (local.get $k) (local.get $sp) (local.get $tsp)){ABANDON}\n      rethrow 0\n    end"),
            };
            // A suspension parks the call's own unit (§15). The first one
            // returns to the caller, whose unit comes back; a later one
            // returns to the event loop, which has none. One that can't
            // suspend puts the caller's back.
            let unit = self.unit_fields();
            let mut locals = locals.to_string();
            let (mut park, mut unpark) = (String::new(), String::new());
            if !unit.is_empty() {
                locals.push_str(" (local $popped i32) (local $u_pending i32)");
                park.push_str("\n    (local.set $u_pending (global.get $pending))");
                unpark.push_str("\n      (global.set $pending (local.get $u_pending))");
            }
            for (g, t) in &unit {
                let _ = write!(locals, " (local $u_{g} {t})");
                let _ = write!(park, "\n    (local.set $u_{g} (global.get ${g}))");
                let _ = write!(unpark, "\n      (global.set ${g} (local.get $u_{g}))");
            }
            let mut abandon = String::new();
            let mut resume = "";
            if counted {
                park.push_str("\n    ");
                park.push_str(DEPTH_OUT);
                abandon.push_str("\n      ");
                abandon.push_str(DEPTH_IN);
                resume = DEPTH_IN;
            }
            if !unit.is_empty() {
                park.push_str("\n    (if (i32.and (i32.eqz (global.get $suspended)) (i32.ne (global.get $usp) (i32.const 0)))\n      (then (call $unit_pop) (local.set $popped (i32.const 1)))\n      (else (call $unit_clear)))");
                let _ = write!(
                    abandon,
                    "\n      (if (local.get $popped) (then (call $unit_push))){unpark}"
                );
            }
            let leave = if unit.is_empty() {
                ""
            } else {
                " (call $unit_clear))\n      (else (call $unit_pop)"
            };
            // The language's frames are stashed with scratch (§16,
            // `stack = bridge`), which a call may have none of.
            let stash = "(local.set $k (call $stash (local.get $b) (local.get $sp) (local.get $tb) (local.get $tsp)))\n    (call $restore (local.get $b) (local.get $tb))";
            let (stash, rest) = match self.l.profile.stack {
                Stack::Bridge => (stash.to_string(), " (call $rest)"),
                Stack::Language => (
                    format!(
                        "(if (i32.or (i32.ne (local.get $sp) (local.get $b)) (i32.ne (local.get $tsp) (local.get $tb)))\n      (then\n        {}))",
                        stash.replace("\n    ", "\n        ")
                    ),
                    "",
                ),
            };
            s.push_str(
                &JSPI
                    .replace("{SP}", &(hdr + 8 + RET_AREA).to_string())
                    .replace("{LOCALS}", &locals)
                    .replace("{WAIT}", wait)
                    .replace("{PARK}", &park)
                    .replace("{ABANDON}", &abandon)
                    .replace(
                        "{RESUME}",
                        &if resume.is_empty() {
                            String::new()
                        } else {
                            format!("\n    {resume}")
                        },
                    )
                    .replace("{UNPARK}", &unpark)
                    .replace("{STASH}", &stash)
                    .replace("{REST}", rest)
                    .replace("{LEAVE}", leave),
            );
        }
        if !self.entries.is_empty() {
            let _ = writeln!(
                s,
                "  (table $entries (export \"entries\") {} funcref)",
                self.entries.len()
            );
        }
        if let Some(a) = &a16 {
            let _ = writeln!(s, "  (func (export \"a16get\") (param $a (ref null {a})) (param $i i32) (result i32) (array.get_u {a} (local.get $a) (local.get $i)))");
            let _ = writeln!(s, "  (func (export \"a16set\") (param $a (ref null {a})) (param $i i32) (param $v i32) (array.set {a} (local.get $a) (local.get $i) (local.get $v)))");
        }
        for f in &self.funcs {
            let _ = writeln!(s, "{f}");
        }
        s.push_str(")\n");
        s
    }

    fn storage_named(&self, st: &Storage, defs: &[Def]) -> String {
        match st {
            Storage::I8 => "i8".into(),
            Storage::I16 => "i16".into(),
            Storage::Val(v) => match v {
                ValType::Ref(r) => match &r.heap {
                    Heap::Def(d) => {
                        let i = defs.iter().position(|x| x == &**d).unwrap();
                        if r.nullable {
                            format!("(ref null $d{i})")
                        } else {
                            format!("(ref $d{i})")
                        }
                    }
                    Heap::Extern if r.nullable => "externref".into(),
                    Heap::Any if r.nullable => "anyref".into(),
                    Heap::Extern => "(ref extern)".into(),
                    Heap::Any => "(ref any)".into(),
                },
                v => v.to_string(),
            },
        }
    }
}

/// The numeric spill slots, 8 bytes each, at the start of scratch memory.
/// The module the bridge module imports its glue functions from.
pub(crate) const GLUE: &str = "tw:glue";

pub(crate) const SPILL_NUMBERS: u32 = 64;
const RET_AREA: u32 = 64;

/// A return area's layout: the direct result's index, the area's address,
/// and each other result's index, type and offset in it.
#[derive(Clone)]
pub struct RetArea {
    pub direct: usize,
    pub base: u32,
    pub slots: Vec<(usize, String, u32)>,
}

/// The scratch memory and table, bump allocated and restored as a stack.
const RUNTIME: &str = r#"  (memory $m (export "memory") 1)
  (table $st (export "table") 0 externref)
  (global (export "hdr") i32 (i32.const {HDR}))
  (data (i32.const {HDR}) "{SP}")
  (func $sp (result i32) (i32.load (i32.const {HDR})))
  (func $tsp (result i32) (i32.load offset=4 (i32.const {HDR})))
  (func $set_sp (param $v i32) (i32.store (i32.const {HDR}) (local.get $v)))
  (func $set_tsp (param $v i32) (i32.store offset=4 (i32.const {HDR}) (local.get $v)))
  ;; Grows the memory to `end`.
  (func $mgrow (param $end i32)
    (local $have i32)
    (local.set $have (i32.shl (memory.size) (i32.const 16)))
    (if (i32.gt_u (local.get $end) (local.get $have))
      (then (if (i32.eq (memory.grow (i32.shr_u (i32.add (i32.sub (local.get $end) (local.get $have)) (i32.const 65535)) (i32.const 16))) (i32.const -1)) (then unreachable)))))
  ;; Makes room for the scratch stack up to `end`, and returns its limit:
  ;; the table allocator's records, or the memory's end.
  (func $sreserve (export "sreserve") (param $end i32) (result i32)
{SRESERVE})
  (func $salloc (param $size i32) (param $align i32) (result i32)
    (local $p i32) (local $end i32)
    (local.set $p (i32.and (i32.add (call $sp) (i32.sub (local.get $align) (i32.const 1))) (i32.sub (i32.const 0) (local.get $align))))
    (local.set $end (i32.add (local.get $p) (local.get $size)))
    (if (i32.gt_u (local.get $end) {LIMIT})
      (then (drop (call $sreserve (local.get $end)))))
    (call $set_sp (local.get $end))
    (local.get $p))
  (func $stalloc (param $n i32) (result i32)
    (local $b i32) (local $end i32)
    (local.set $b (call $tsp))
    (local.set $end (i32.add (local.get $b) (local.get $n)))
    (if (i32.gt_u (local.get $end) (table.size $st))
      (then (if (i32.eq (table.grow $st (ref.null extern) (i32.sub (local.get $end) (table.size $st))) (i32.const -1)) (then unreachable))))
    (call $set_tsp (local.get $end))
    (local.get $b))
  (func $restore (param $sp i32) (param $tsp i32)
    (table.fill $st (local.get $tsp) (ref.null extern) (i32.sub (call $tsp) (local.get $tsp)))
    (call $set_tsp (local.get $tsp))
    (call $set_sp (local.get $sp)))
"#;

/// The scratch stack's limit, and `$sreserve`'s body: past the stack, the
/// table allocator's records when there are any, or the memory's end.
const RECORDS_LIMIT: &str = "(global.get $rb)";
const RECORDS_RESERVE: &str = r#"    (if (i32.gt_u (local.get $end) (global.get $rb))
      (then (call $rmove (local.get $end))))
    (global.get $rb)"#;
const MEMORY_LIMIT: &str = "(i32.shl (memory.size) (i32.const 16))";
const MEMORY_RESERVE: &str = r#"    (call $mgrow (local.get $end))
    (i32.shl (memory.size) (i32.const 16))"#;

// The free lists' heads are the first 128 bytes of the records, which are
// the records of slots below `heap_base`.
const _: () = assert!(protocol::DEFAULT_HEAP_BASE * 12 >= 128);

/// `tw:table` and its bases (§14), which the bridge always defines.
const TABLE: &str = r#"  (table $tw (export "ttable") {HEAP} externref)
  (global (export "stack_base") i32 (i32.const {STACK}))
  (global (export "const_base") i32 (i32.const {CONST}))
  (global (export "heap_base") i32 (i32.const {HEAP}))
"#;

/// The allocator of `[heap_base, ..)` (§14). Each slot below `$tcap` has a
/// 12-byte record at `$rb + slot * 12` in the scratch memory `$m`: a tag,
/// and the `next` and `prev` links of a free list. The records are the end
/// of `$m`, past the scratch stack, which can't move while it's live: when
/// the stack would reach them, they move up instead (`$rmove`), and the
/// memory past them is zero. The tag is `-1` for a live slot, `-2` for a
/// single slot on the quick list, the block's size at a free block's first
/// and last slots, and 0 inside a free block. Free blocks merge with their
/// neighbours on the way in and sit on doubly linked lists by size class
/// (the size's highest bit), whose heads are the first 128 bytes at `$rb`,
/// with a bit per non-empty class in `$mask`. A single slot freed goes onto
/// the quick list instead, unmerged, so `alloc(1)` and `free(1)` cost a tag
/// and a link, inline. The quick list is merged into the blocks only when a
/// run finds none to fit, so a run never scans live slots.
const ALLOC: &str = r#"  (global $rb (mut i32) (i32.const 65536))
  (global $rlen (mut i32) (i32.const 0))
  (global $tcap (mut i32) (i32.const {HEAP}))
  (func $rec (param $s i32) (result i32)
    (i32.add (global.get $rb) (i32.mul (local.get $s) (i32.const 12))))
  ;; Moves the records up past `end`, the scratch stack's new end. Only the
  ;; allocator points into them, and it isn't running. Each move copies
  ;; them, so past 64 KiB of records the memory grows by up to twice their
  ;; size more than it needs, or the memory's size if that's less, and by
  ;; what it needs when that fails.
  (func $rmove (param $end i32)
    (local $top i32) (local $pages i32) (local $need i32) (local $more i32) (local $to i64)
    (local.set $top (i32.add (local.get $end) (global.get $rlen)))
    (if (i32.lt_u (local.get $top) (local.get $end)) (then unreachable))
    (local.set $pages (i32.add (i32.shr_u (local.get $top) (i32.const 16))
      (i32.ne (i32.and (local.get $top) (i32.const 65535)) (i32.const 0))))
    (if (i32.gt_u (local.get $pages) (memory.size))
      (then
        (local.set $need (i32.sub (local.get $pages) (memory.size)))
        (local.set $more (local.get $need))
        (if (i32.ge_u (global.get $rlen) (i32.const 65536))
          (then
            (local.set $more (i32.shr_u (global.get $rlen) (i32.const 15)))
            (if (i32.gt_u (local.get $more) (memory.size)) (then (local.set $more (memory.size))))
            (if (i32.lt_u (local.get $more) (local.get $need)) (then (local.set $more (local.get $need))))))
        (if (i32.eq (memory.grow (local.get $more)) (i32.const -1))
          (then
            (if (i32.eq (local.get $more) (local.get $need)) (then unreachable))
            (if (i32.eq (memory.grow (local.get $need)) (i32.const -1)) (then unreachable))))))
    ;; The memory's end can be 4 GiB, past an `i32`.
    (local.set $to (i64.sub (i64.shl (i64.extend_i32_u (memory.size)) (i64.const 16))
      (i64.extend_i32_u (global.get $rlen))))
    (if (i64.gt_u (local.get $to) (i64.const 0xfffffffc)) (then (local.set $to (i64.const 0xfffffffc))))
    (if (i64.lt_u (local.get $to) (i64.extend_i32_u (local.get $end))) (then unreachable))
    (memory.copy (i32.wrap_i64 (local.get $to)) (global.get $rb) (global.get $rlen))
    (global.set $rb (i32.wrap_i64 (local.get $to))))
  (global $qhead (mut i32) (i32.const 0))
  (global $mask (mut i32) (i32.const 0))
  (global $tlive (mut i32) (i32.const 0))
  (func $tag (param $s i32) (result i32) (i32.load (call $rec (local.get $s))))
  (func $set_tag (param $s i32) (param $v i32) (i32.store (call $rec (local.get $s)) (local.get $v)))
  (func $next (param $s i32) (result i32) (i32.load offset=4 (call $rec (local.get $s))))
  (func $set_next (param $s i32) (param $v i32) (i32.store offset=4 (call $rec (local.get $s)) (local.get $v)))
  (func $prev (param $s i32) (result i32) (i32.load offset=8 (call $rec (local.get $s))))
  (func $set_prev (param $s i32) (param $v i32) (i32.store offset=8 (call $rec (local.get $s)) (local.get $v)))
  (func $class (param $size i32) (result i32) (i32.sub (i32.const 31) (i32.clz (local.get $size))))
  (func $head (param $c i32) (result i32) (i32.load (i32.add (global.get $rb) (i32.shl (local.get $c) (i32.const 2)))))
  (func $set_head (param $c i32) (param $s i32) (i32.store (i32.add (global.get $rb) (i32.shl (local.get $c) (i32.const 2))) (local.get $s)))
  (func $link (param $s i32) (param $size i32)
    (local $c i32) (local $h i32)
    (local.set $c (call $class (local.get $size)))
    (local.set $h (call $head (local.get $c)))
    (call $set_tag (local.get $s) (local.get $size))
    (call $set_tag (i32.sub (i32.add (local.get $s) (local.get $size)) (i32.const 1)) (local.get $size))
    (call $set_next (local.get $s) (local.get $h))
    (call $set_prev (local.get $s) (i32.const 0))
    (if (local.get $h) (then (call $set_prev (local.get $h) (local.get $s))))
    (call $set_head (local.get $c) (local.get $s))
    (global.set $mask (i32.or (global.get $mask) (i32.shl (i32.const 1) (local.get $c)))))
  (func $unlink (param $s i32) (param $size i32)
    (local $c i32) (local $n i32) (local $p i32)
    (local.set $c (call $class (local.get $size)))
    (local.set $n (call $next (local.get $s)))
    (local.set $p (call $prev (local.get $s)))
    (if (local.get $p)
      (then (call $set_next (local.get $p) (local.get $n)))
      (else
        (call $set_head (local.get $c) (local.get $n))
        (if (i32.eqz (local.get $n))
          (then (global.set $mask (i32.and (global.get $mask) (i32.xor (i32.shl (i32.const 1) (local.get $c)) (i32.const -1))))))))
    (if (local.get $n) (then (call $set_prev (local.get $n) (local.get $p)))))
  ;; Frees `[b, e)`, whose tags are already 0, merging it with a free block
  ;; on either side.
  (func $merge (param $b i32) (param $e i32)
    (local $t i32)
    (if (i32.gt_u (local.get $b) (i32.const {HEAP}))
      (then
        (local.set $t (call $tag (i32.sub (local.get $b) (i32.const 1))))
        (if (i32.gt_s (local.get $t) (i32.const 0))
          (then
            (call $set_tag (i32.sub (local.get $b) (i32.const 1)) (i32.const 0))
            (local.set $b (i32.sub (local.get $b) (local.get $t)))
            (call $unlink (local.get $b) (local.get $t))))))
    (if (i32.lt_u (local.get $e) (global.get $tcap))
      (then
        (local.set $t (call $tag (local.get $e)))
        (if (i32.gt_s (local.get $t) (i32.const 0))
          (then
            (call $unlink (local.get $e) (local.get $t))
            (call $set_tag (local.get $e) (i32.const 0))
            (local.set $e (i32.add (local.get $e) (local.get $t)))))))
    (call $link (local.get $b) (i32.sub (local.get $e) (local.get $b))))
  ;; Merges the quick list into the blocks.
  (func $drain
    (local $s i32)
    (block $done (loop $l
      (local.set $s (global.get $qhead))
      (br_if $done (i32.eqz (local.get $s)))
      (global.set $qhead (call $next (local.get $s)))
      (call $set_tag (local.get $s) (i32.const 0))
      (call $merge (local.get $s) (i32.add (local.get $s) (i32.const 1)))
      (br $l))))
  ;; Grows the allocator's slots by at least `n`, doubling them, and
  ;; returns the free block at their end, which the new slots join.
  (func $grow (param $n i32) (result i32)
    (local $old i32) (local $end i32)
    (local.set $old (global.get $tcap))
    (local.set $end (i32.add (local.get $old)
      (select (local.get $n) (local.get $old) (i32.gt_u (local.get $n) (local.get $old)))))
    (if (i32.lt_u (local.get $end) (local.get $old)) (then unreachable))
    (if (i32.gt_u (local.get $end) (table.size $tw))
      (then
        (if (i32.eq (table.grow $tw (ref.null extern) (i32.sub (local.get $end) (table.size $tw))) (i32.const -1))
          (then unreachable))))
    ;; The records are the end of `$m`, and the memory past them is zero,
    ;; so they extend in place.
    (global.set $rlen (i32.mul (local.get $end) (i32.const 12)))
    (if (i32.lt_u (i32.add (global.get $rb) (global.get $rlen)) (global.get $rb)) (then unreachable))
    (call $mgrow (i32.add (global.get $rb) (global.get $rlen)))
    (global.set $tcap (local.get $end))
    (call $merge (local.get $old) (local.get $end))
    (i32.sub (local.get $end) (call $tag (i32.sub (local.get $end) (i32.const 1)))))
  ;; Takes `n` slots from the end of the free block at `s`.
  (func $carve (param $s i32) (param $n i32) (result i32)
    (local $size i32) (local $out i32) (local $i i32) (local $z i32)
    (local.set $size (call $tag (local.get $s)))
    (call $unlink (local.get $s) (local.get $size))
    (if (i32.gt_u (local.get $size) (local.get $n))
      (then (call $link (local.get $s) (i32.sub (local.get $size) (local.get $n)))))
    (local.set $out (i32.add (local.get $s) (i32.sub (local.get $size) (local.get $n))))
    (local.set $i (i32.add (global.get $rb) (i32.mul (local.get $out) (i32.const 12))))
    (local.set $z (i32.add (global.get $rb) (i32.mul (i32.add (local.get $out) (local.get $n)) (i32.const 12))))
    (block $done (loop $l
      (br_if $done (i32.ge_u (local.get $i) (local.get $z)))
      (i32.store (local.get $i) (i32.const -1))
      (local.set $i (i32.add (local.get $i) (i32.const 12)))
      (br $l)))
    (global.set $tlive (i32.add (global.get $tlive) (local.get $n)))
    (local.get $out))
  (func $talloc (export "talloc") (param $n i32) (result i32)
    (local $s i32) (local $a i32) (local $c i32) (local $m i32)
    (if (i32.eq (local.get $n) (i32.const 1))
      (then
{ALLOC_ONE}
        (if (local.get $s) (then (return (local.get $s))))))
    (if (i32.eqz (local.get $n)) (then (return (i32.const 0))))
    ;; The smallest class whose every block fits `n`.
    (local.set $c (i32.sub (i32.const 32) (i32.clz (i32.sub (local.get $n) (i32.const 1)))))
    (loop $retry
      ;; The head of the class below it may fit too.
      (if (i32.and (i32.ne (local.get $c) (call $class (local.get $n)))
            (i32.ne (i32.and (global.get $mask) (i32.shl (i32.const 1) (i32.sub (local.get $c) (i32.const 1)))) (i32.const 0)))
        (then
          (local.set $s (call $head (i32.sub (local.get $c) (i32.const 1))))
          (if (i32.ge_u (call $tag (local.get $s)) (local.get $n))
            (then (return (call $carve (local.get $s) (local.get $n)))))))
      (local.set $m
        (if (result i32) (i32.lt_u (local.get $c) (i32.const 32))
          (then (i32.and (global.get $mask) (i32.shl (i32.const -1) (local.get $c))))
          (else (i32.const 0))))
      (if (local.get $m)
        (then (return (call $carve (call $head (i32.ctz (local.get $m))) (local.get $n)))))
      (if (global.get $qhead) (then (call $drain) (br $retry))))
    (call $carve (call $grow (local.get $n)) (local.get $n)))
  (func $tfree (export "tfree") (param $b i32) (param $n i32)
    (local $e i32) (local $i i32) (local $a i32) (local $z i32)
    (if (i32.eq (local.get $n) (i32.const 1))
      (then
{FREE_ONE}
        (return)))
    (if (i32.eqz (local.get $n)) (then (return)))
    ;; Null and the constants are static.
    (if (i32.lt_u (local.get $b) (i32.const {HEAP}))
      (then{CHECK_LOW} (return)))
    (local.set $e (i32.add (local.get $b) (local.get $n)))
    (if (i32.or (i32.lt_u (local.get $e) (local.get $b)) (i32.gt_u (local.get $e) (global.get $tcap)))
      (then unreachable))
{CHECK_LIVE}
{CLEAR}
    (global.set $tlive (i32.sub (global.get $tlive) (local.get $n)))
    (local.set $a (i32.add (global.get $rb) (i32.mul (local.get $b) (i32.const 12))))
    (local.set $z (i32.add (global.get $rb) (i32.mul (local.get $e) (i32.const 12))))
    (block $done (loop $l
      (br_if $done (i32.ge_u (local.get $a) (local.get $z)))
      (i32.store (local.get $a) (i32.const 0))
      (local.set $a (i32.add (local.get $a) (i32.const 12)))
      (br $l)))
    (call $merge (local.get $b) (local.get $e)))
  (func (export "tlive") (result i32) (global.get $tlive))
  ;; A reference into a new slot the receiver owns; null is slot 0.
  (func $tput (export "tput") (param $v externref) (result i32)
    (local $s i32) (local $a i32)
    (if (ref.is_null (local.get $v)) (then (return (i32.const 0))))
{ALLOC_ONE}
    (if (i32.eqz (local.get $s)) (then (local.set $s (call $talloc (i32.const 1)))))
    (table.set $tw (local.get $s) (local.get $v))
    (local.get $s))
  ;; `tw:table` `dup` and `is_null`, for a language that can't reach the
  ;; table (§14).
  (func (export "tdup") (param $b i32) (result i32)
    (call $tput (table.get $tw (local.get $b))))
  (func (export "tisnull") (param $b i32) (result i32)
    (ref.is_null (table.get $tw (local.get $b))))
  ;; `copy`: `src`'s `n` references into `dst`'s, which are the language's.
  (func (export "tcopy") (param $d i32) (param $s i32) (param $n i32)
    (local $a i32) (local $z i32)
    (if (i32.eqz (local.get $n)) (then (return))){CHECK_COPY}
    (if (i32.eq (local.get $n) (i32.const 1))
      (then (table.set $tw (local.get $d) (table.get $tw (local.get $s))))
      (else (table.copy $tw $tw (local.get $d) (local.get $s) (local.get $n)))))
  ;; A slot's reference, freeing the slot.
  (func $ttake (export "ttake") (param $b i32) (result externref)
    (local $v externref) (local $a i32)
    (local.set $v (table.get $tw (local.get $b)))
{FREE_ONE}
    (local.get $v))
"#;

/// `alloc(1)` off the quick list into `$s`, or 0 when it's empty.
const ALLOC_ONE: &str = r#"    (local.set $s (global.get $qhead))
    (if (local.get $s)
      (then
        (local.set $a (i32.add (global.get $rb) (i32.mul (local.get $s) (i32.const 12))))
        (global.set $qhead (i32.load offset=4 (local.get $a)))
        (i32.store (local.get $a) (i32.const -1))
        (global.set $tlive (i32.add (global.get $tlive) (i32.const 1)))))"#;

/// Clears `[b, e)`. `table.fill` is a call out of Wasm, which costs more
/// than a slot at a time up to 64 slots or so.
const CLEAR: &str = r#"    (if (i32.le_u (local.get $n) (i32.const 64))
      (then
        (local.set $i (local.get $b))
        (block $done (loop $l
          (br_if $done (i32.ge_u (local.get $i) (local.get $e)))
          (table.set $tw (local.get $i) (ref.null extern))
          (local.set $i (i32.add (local.get $i) (i32.const 1)))
          (br $l))))
      (else (table.fill $tw (local.get $b) (ref.null extern) (local.get $n))))"#;

/// `free($b, 1)` onto the quick list; a slot below `heap_base` is static.
const FREE_ONE: &str = r#"    (if (i32.ge_u (local.get $b) (i32.const {HEAP}))
      (then
        (if (i32.ge_u (local.get $b) (global.get $tcap)) (then unreachable))
        (local.set $a (i32.add (global.get $rb) (i32.mul (local.get $b) (i32.const 12)))){CHECK_ONE}
        (table.set $tw (local.get $b) (ref.null extern))
        (global.set $tlive (i32.sub (global.get $tlive) (i32.const 1)))
        (i32.store (local.get $a) (i32.const -2))
        (i32.store offset=4 (local.get $a) (global.get $qhead))
        (global.set $qhead (local.get $b))))"#;

/// `throws = status` (§15): `set:` with null rethrows the kept exception,
/// which must be there, and with a JS value makes one of it.
const RETHROW: &str = r#"  (func $rethrow (export "rethrow") (param $v externref)
    (if (ref.is_null (local.get $v))
      (then
        (if (ref.is_null (global.get $exnref)) (then unreachable))
        (global.set $pref (global.get $exnref)))
      (else
        (global.set $pref (block $c (result exnref)
          (try_table (catch_all_ref $c) (throw $js (local.get $v)))
          unreachable))))
    (global.set $pval (ref.null extern))
    (global.set $pending (i32.const 1)))
  (func $kept_exn (export "kept_exn") (result externref) (global.get $exn))
"#;

/// What a status wrapper calls: a function of the bridge module's own, or
/// a glue import.
pub(crate) enum Inner {
    Own(String),
    Glue(String),
}

/// A `tw:future` suspension's result while it's parked (§16).
pub(crate) const PARKED: i32 = i32::MIN;

/// `$depth` (§15): the guarded entries and roots running, entered and left
/// on their own paths, so one a trap unwinds through stays counted.
const DEPTH_IN: &str = "(global.set $depth (i32.add (global.get $depth) (i32.const 1)))";
const DEPTH_OUT: &str = "(global.set $depth (i32.sub (global.get $depth) (i32.const 1)))";

/// JSPI (§16). `base` and `tbase` are the scratch the running promising
/// call found at its root: a suspension stashes what's live above them in
/// JS, empties scratch to them, and puts it all back once resumed, since
/// other calls run on scratch while it's parked. `suspended` makes a root
/// whose stack suspended empty scratch on its way out. JS restores all
/// three around a promising call, which returns at its first suspension
/// to whatever was running. Under `stack = bridge` the stash holds the
/// language's shadow frames and per-thread statics too, and `rest`
/// empties its stack as `leave` does scratch.
const JSPI: &str = r#"  (global $base (export "base") (mut i32) (i32.const 0))
  (global $tbase (export "tbase") (mut i32) (i32.const 0))
  (global $suspended (export "suspended") (mut i32) (i32.const 0))
  (func $unpark (param $k externref) (param $sp i32) (param $tsp i32)
    (if (i32.eqz (ref.is_null (local.get $k))) (then (call $unstash (local.get $k))))
    (call $set_sp (local.get $sp))
    (call $set_tsp (local.get $tsp)))
  (func $parked (result i32)
    (local $b i32) (local $tb i32) (local $sp i32) (local $tsp i32) (local $k externref) (local $r i32){LOCALS}
    (local.set $b (global.get $base))
    (local.set $tb (global.get $tbase))
    (local.set $sp (call $sp))
    (local.set $tsp (call $tsp))
    {STASH}{PARK}
    {WAIT}{RESUME}
    (call $unpark (local.get $k) (local.get $sp) (local.get $tsp)){UNPARK}
    (global.set $base (local.get $b))
    (global.set $tbase (local.get $tb))
    (global.set $suspended (i32.const 1))
    (local.get $r))
  (func $leave
    (if (global.get $suspended)
      (then (call $restore (i32.const {SP}) (i32.const 0)) (global.set $suspended (i32.const 0)){REST}{LEAVE})))
"#;

/// `rethrow_uncatchable(e)`: throws `e` under a handler, through the
/// glue's `throw_value`. It returns when Wasm catches `e`, and unwinds
/// with what it can't catch: a trap, or an exception the engine makes
/// uncatchable. The glue tests what unwound a call into the language with
/// it (§15).
const RETHROW_UNCATCHABLE: &str = r#"  (func (export "rethrow_uncatchable") (param $e externref)
    (block $caught (try_table (catch_all $caught) (call $throw_value (local.get $e)))))
"#;

/// `rethrow_uncatchable(e)` under legacy EH.
const RETHROW_UNCATCHABLE_LEGACY: &str = r#"  (func (export "rethrow_uncatchable") (param $e externref)
    try
      (call $throw_value (local.get $e))
    catch_all
    end)
"#;

/// `allocn(q, n)`: `n` language allocations in one call, from the sizes
/// at `q` to the addresses after them, through the language's
/// `tw:realloc` in `rtab`. An empty one is the dangling 1.
const ALLOCN: &str = r#"  (type $realloc (func (param i32 i32 i32 i32) (result i32)))
  (table $rtab (export "rtab") 1 funcref)
  (func (export "allocn") (param $q i32) (param $n i32)
    (local $i i32) (local $a i32) (local $size i32)
    (block $b (loop $l (br_if $b (i32.ge_u (local.get $i) (local.get $n)))
      (local.set $a (i32.add (local.get $q) (i32.shl (local.get $i) (i32.const 2))))
      (local.set $size (i32.load (local.get $a)))
      (i32.store (i32.add (local.get $a) (i32.shl (local.get $n) (i32.const 2)))
        (if (result i32) (local.get $size)
          (then (call_indirect $rtab (type $realloc) (i32.const 0) (i32.const 0) (i32.const 1) (local.get $size) (i32.const 0)))
          (else (i32.const 1))))
      (local.set $i (i32.add (local.get $i) (i32.const 1))) (br $l))))
"#;

/// The spill of `results = single` (§12, §14): two FIFO streams, extern
/// references in `tw:table` growing down from `const_base`, and numbers in
/// 8-byte scratch slots. Each stream resets once drained, so it's empty at
/// every crossing.
const SPILL: &str = r#"  (global $rh (mut i32) (i32.const {CONST}))
  (global $rt (mut i32) (i32.const {CONST}))
  (global $nh (mut i32) (i32.const 0))
  (global $nt (mut i32) (i32.const 0))
  (func $settle
    (if (i32.eq (global.get $rh) (global.get $rt))
      (then (global.set $rh (i32.const {CONST})) (global.set $rt (i32.const {CONST}))))
    (if (i32.eq (global.get $nh) (global.get $nt))
      (then (global.set $nh (i32.const 0)) (global.set $nt (i32.const 0)))))
  (func $nslot (result i32)
    (if (i32.ge_u (global.get $nt) (i32.const {NUMBERS})) (then (call $fault (i32.const 1)) unreachable))
    (global.set $nt (i32.add (global.get $nt) (i32.const 1)))
    (i32.shl (i32.sub (global.get $nt) (i32.const 1)) (i32.const 3)))
  (func $nnext (result i32)
    (if (i32.ge_u (global.get $nh) (global.get $nt)) (then (call $fault (i32.const 0)) unreachable))
    (global.set $nh (i32.add (global.get $nh) (i32.const 1)))
    (i32.shl (i32.sub (global.get $nh) (i32.const 1)) (i32.const 3)))
  (func $push_externref (export "push_externref") (param $v externref)
    (if (i32.le_u (global.get $rt) (i32.const {STACK})) (then (call $fault (i32.const 1)) unreachable))
    (global.set $rt (i32.sub (global.get $rt) (i32.const 1)))
    (table.set $tw (global.get $rt) (local.get $v)))
  (func $pop_externref (export "pop_externref") (result externref)
    (local $v externref)
    (if (i32.le_u (global.get $rh) (global.get $rt)) (then (call $fault (i32.const 0)) unreachable))
    (global.set $rh (i32.sub (global.get $rh) (i32.const 1)))
    (local.set $v (table.get $tw (global.get $rh)))
    (table.set $tw (global.get $rh) (ref.null extern))
    (call $settle)
    (local.get $v))
  ;; Under `refs = index` a reference is a slot on the numbers' stream,
  ;; which a reset drops unfreed: a fault leaks it.
  (func $spill_reset (export "spill_reset")
    (table.fill $tw (global.get $rt) (ref.null extern) (i32.sub (i32.const {CONST}) (global.get $rt)))
    (global.set $rh (i32.const {CONST}))
    (global.set $rt (i32.const {CONST}))
    (global.set $nh (i32.const 0))
    (global.set $nt (i32.const 0)))
  (func $spill_empty (export "spill_empty") (result i32)
    (i32.and (i32.eq (global.get $rh) (global.get $rt)) (i32.eq (global.get $nh) (global.get $nt))))
  (func $spill_check
    (if (i32.eqz (call $spill_empty)) (then (call $fault (i32.const 2)) unreachable)))
"#;
