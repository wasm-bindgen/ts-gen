//! The JS glue: every conversion between the JS ABI and the glue wire
//! (IR.md §7–§13, §15).
//!
//! The glue only ever sees linear forms ([`crate::form`]), so one set of
//! conversions serves every profile: a GC value reaches it already
//! translated into the bridge's scratch space. Validation, `@js` call
//! shapes, enum discrimination and error mapping all happen here, in one
//! crossing per call.

use std::collections::{HashMap, HashSet};
use std::fmt::Write;
use std::rc::Rc;

use ts_gen_abi::enums;
use ts_gen_abi::instance::{self, Alt, Head};
use ts_gen_abi::ir::*;
use ts_gen_abi::key::{location, Keyed, Role, Trust};
use ts_gen_abi::layout::{
    ArmLayout, EnumLayout, Host, Kind, Layouts, Lend, Origin, Pos, Position, Repr, ScalarNull,
    Shape, Signature,
};
use ts_gen_abi::profile::{BoxNone, Carrier, Encoding, Refs, StrCarrier, Throws, Validation};
use ts_gen_abi::resolve::{Context, Location, Symbols, Target, TypeDecl};
use ts_gen_abi::text;

use crate::entry::ExportClass;
use crate::form::{scalar_jv, Forms, Jv, Num, Space, Store};
use crate::plan::{Func, Op};
use crate::{unsupported, Error, Result};

/// Whether the instance has terminated, where an import throws (§15): what
/// unwound a call into the language and isn't judged yet is judged here,
/// and counts as terminated where it can't be.
pub(crate) const TERMINATED: &str = "$aborted || ($unwound && $dead())";

/// A JS string literal.
pub fn js_str(s: &str) -> String {
    let mut out = String::from("\"");
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 || c == '\u{2028}' || c == '\u{2029}' => {
                let _ = write!(out, "\\u{:04x}", c as u32);
            }
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

pub(crate) fn is_ident(s: &str) -> bool {
    let mut cs = s.chars();
    cs.next()
        .is_some_and(|c| c.is_ascii_alphabetic() || c == '_' || c == '$')
        && cs.all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '$')
}

/// `base.name`, or `base["name"]` when `name` isn't an identifier.
pub fn prop(base: &str, name: &str) -> String {
    if is_ident(name) {
        format!("{base}.{name}")
    } else {
        format!("{base}[{}]", js_str(name))
    }
}

/// `base?.name`, or `base?.["name"]` when `name` isn't an identifier.
fn opt_prop(base: &str, name: &str) -> String {
    if is_ident(name) {
        format!("{base}?.{name}")
    } else {
        format!("{base}?.[{}]", js_str(name))
    }
}

/// Statements of one generated function, with fresh temporaries.
#[derive(Default)]
pub struct Body {
    lines: Vec<String>,
    pub(crate) depth: usize,
    n: usize,
}

impl Body {
    pub(crate) fn line(&mut self, s: impl AsRef<str>) {
        let pad = "  ".repeat(self.depth + 1);
        self.lines.push(format!("{pad}{}", s.as_ref()));
    }

    pub(crate) fn open(&mut self, s: impl AsRef<str>) {
        self.line(s);
        self.depth += 1;
    }

    pub(crate) fn close(&mut self, s: impl AsRef<str>) {
        self.depth -= 1;
        self.line(s);
    }

    pub(crate) fn fresh(&mut self) -> String {
        self.n += 1;
        format!("t{}", self.n)
    }

    /// Binds `expr` to a fresh `const` unless it's already a plain name.
    pub(crate) fn bind(&mut self, expr: String) -> String {
        if is_ident(&expr) || expr.parse::<f64>().is_ok() {
            return expr;
        }
        let t = self.fresh();
        self.line(format!("const {t} = {expr};"));
        t
    }

    pub(crate) fn finish(self, head: &str) -> String {
        let mut s = format!("{head} {{\n");
        for l in self.lines {
            s.push_str(&l);
            s.push('\n');
        }
        s.push('}');
        s
    }
}

pub struct Glue<'a, 'b> {
    pub l: &'b Layouts<'a>,
    pub f: &'b Forms,
    pub ir: &'a Ir,
    /// The lib IRs `ir` resolves against.
    pub libs: Vec<&'a Ir>,
    pub validation: Validation,
    /// The function and future types a trusted binding's signature
    /// reaches, and those an untrusted binding's or a box operation's does
    /// (§10).
    pub(crate) trusted_types: HashSet<String>,
    pub(crate) untrusted_types: HashSet<String>,
    pub helpers: Vec<String>,
    pub(crate) memo: HashMap<String, String>,
    pub modules: Vec<String>,
    /// The class values checks test against, as `$cls{i}`, resolved once
    /// at instantiate time.
    pub classes: Vec<String>,
    /// Tag variables, by enum path.
    pub tags: Vec<(String, String, Rc<EnumLayout>)>,
    n: usize,
    /// The language exports entries call, as `$E[i]`.
    pub entries: Vec<(String, Signature)>,
    pub(crate) entry_memo: HashMap<String, usize>,
    /// Pairing registries, as declarations.
    pub handles: Vec<String>,
    /// The drop exports finalizers call.
    pub drops: Vec<String>,
    pub export_classes: Vec<ExportClass<'a>>,
    /// Whether the language drives loops through the bridge (§16).
    pub loops: bool,
    /// The return area of the import `func` is generating, if it has one.
    pub ret: Option<crate::wat::RetArea>,
    /// Whether the glue wrote `ret`; a glue returning a helper's array
    /// leaves it to a wrapper.
    pub ret_used: bool,
    /// The nullable parameters of the member being written: a path
    /// through one is `undefined` when it's absent (§7).
    nullable: HashSet<String>,
    /// Whether an `arr<str>` lowers through the bridge's `allocn`.
    pub allocn: bool,
    /// Whether the glue allocates or frees slots of the language's table.
    pub talloc: bool,
    /// Whether the glue hands the language slots it owns.
    pub lang_slots: bool,
    /// The GC values the bridge module converts in and out of the
    /// language's table (`$B.c{i}`, `$B.d{i}`).
    pub convs: Vec<Repr>,
    /// The language module's export names, where mono export variants are
    /// found (§13).
    pub lang_exports: Vec<String>,
    /// A mono export variant's type arguments, by its key.
    pub(crate) mono_targs: HashMap<String, Vec<Type>>,
}

/// An arm `enum_lower` tests: the arm of each enum on the way down to a
/// nested enum's arm.
struct Leaf {
    route: Vec<usize>,
}

#[derive(Clone, Copy)]
pub struct Mode {
    /// Tested against its type, else trusted (§10).
    pub checked: bool,
    /// `tw:unbox` and `tw:arr get`: a nullable box reads `undefined` as
    /// none, where a box position passes it through (§13).
    pub unbox: bool,
    /// From a trusted binding: unless it's validated, a literal isn't
    /// compared.
    pub trusted: bool,
}

impl Mode {
    /// A value the bridge built itself.
    const OWN: Mode = Mode {
        checked: false,
        unbox: false,
        trusted: true,
    };

    /// What a helper's body depends on.
    fn key(self) -> String {
        format!(
            "{} {} {}",
            self.checked,
            self.unbox,
            self.trusted && !self.checked
        )
    }
}

pub(crate) fn lit(l: &Literal) -> String {
    match l {
        Literal::Str(s) => js_str(s),
        Literal::Int(i) => i.to_string(),
        Literal::Float(n) => n.to_string(),
        Literal::Bool(b) => b.to_string(),
        Literal::Null => "null".into(),
    }
}

/// `v` as the bytes of a `buffer`: a view over the object's byte window.
fn bytes_of(v: &str, checked: bool) -> String {
    match checked {
        true => format!("$bytes({v})"),
        false => format!(
            "({v} instanceof ArrayBuffer ? new Uint8Array({v}) : new Uint8Array({v}.buffer, {v}.byteOffset, {v}.byteLength))"
        ),
    }
}

/// `v` as the subject of `("tw:unbox", u8[])`: any buffer as its bytes,
/// validated or not (§11), and an empty as it is. A `Uint8Array` is its
/// bytes already, read by its `length` as a `u8[]` is.
fn unbox_bytes(v: &str, checked: bool) -> String {
    format!(
        "{v} == null || {v} instanceof Uint8Array ? {v} : {}",
        bytes_of(v, checked)
    )
}

fn typed_array(s: Scalar) -> &'static str {
    s.typed_array().expect("validated: a `vec` element")
}

/// `v` as what a `T[]` copies from: its typed array, tested as one when
/// checked, the bytes of a `buffer`, or the bigint itself.
fn typed_check(r: &Repr, v: &str, m: Mode) -> String {
    let what = js_str(&r.ty);
    match &r.kind {
        Kind::Vec { bigint: true, .. } if m.checked => format!("$bigint({v}, {what})"),
        Kind::Vec { buffer: true, .. } => bytes_of(v, m.checked),
        Kind::Vec {
            elem,
            bigint: false,
            ..
        } if m.checked => format!("$typed({v}, {}, {what})", typed_array(*elem)),
        _ => v.to_string(),
    }
}

/// `v` as the JS value of a `T[]`: a fresh typed array, so neither side
/// sees the other's later writes (§12), or the bigint, a primitive.
fn host_vec(r: &Repr, v: &str, m: Mode) -> String {
    let check = typed_check(r, v, m);
    match &r.kind {
        Kind::Vec {
            elem,
            bigint: false,
            ..
        } => format!("{}.from({check})", typed_array(*elem)),
        _ => check,
    }
}

fn lift_scalar(s: Scalar, w: &str) -> String {
    match s {
        Scalar::Bool => format!("({w} !== 0)"),
        Scalar::I8 => format!("({w} << 24 >> 24)"),
        Scalar::U8 => format!("({w} & 255)"),
        Scalar::I16 => format!("({w} << 16 >> 16)"),
        Scalar::U16 => format!("({w} & 65535)"),
        Scalar::U32 => format!("({w} >>> 0)"),
        Scalar::I53 => format!("$liftI53({w})"),
        Scalar::U53 => format!("$liftU53({w})"),
        Scalar::U64 => format!("BigInt.asUintN(64, {w})"),
        Scalar::I32 | Scalar::I64 | Scalar::F16 | Scalar::F32 | Scalar::F64 => w.to_string(),
    }
}

fn lower_scalar(s: Scalar, v: &str, m: Mode) -> String {
    // Trusted, a narrow carrier still narrows, so the language reads it in
    // range whatever the value. The rest is Wasm's own conversion.
    if !m.checked {
        return match s {
            Scalar::Bool => format!("({v} ? 1 : 0)"),
            Scalar::I8 => format!("({v} << 24 >> 24)"),
            Scalar::U8 => format!("({v} & 255)"),
            Scalar::I16 => format!("({v} << 16 >> 16)"),
            Scalar::U16 => format!("({v} & 65535)"),
            Scalar::I53 | Scalar::U53 | Scalar::I64 | Scalar::U64 => format!("BigInt({v})"),
            Scalar::I32 | Scalar::U32 | Scalar::F16 | Scalar::F32 | Scalar::F64 => v.to_string(),
        };
    }
    let int = |lo: i64, hi: i64| format!("$int({v}, {lo}, {hi}, {})", js_str(s.name()));
    match s {
        Scalar::Bool => format!("$bool({v})"),
        Scalar::I8 => int(-128, 127),
        Scalar::U8 => int(0, 255),
        Scalar::I16 => int(-32768, 32767),
        Scalar::U16 => int(0, 65535),
        Scalar::I32 => int(i32::MIN as i64, i32::MAX as i64),
        Scalar::U32 => int(0, u32::MAX as i64),
        Scalar::I53 => format!("$i53({v})"),
        Scalar::U53 => format!("$u53({v})"),
        Scalar::I64 => format!("$i64({v})"),
        Scalar::U64 => format!("$u64({v})"),
        Scalar::F16 | Scalar::F32 | Scalar::F64 => format!("$num({v}, {})", js_str(s.name())),
    }
}

/// The `typeof` test of a scalar. An `i64` or `u64` value may be a number
/// (§10), which as an arm's test it leaves to a later arm (§8).
fn scalar_test(s: Scalar, v: &str, arm: bool) -> String {
    match s {
        Scalar::Bool => format!("typeof {v} === \"boolean\""),
        Scalar::I64 | Scalar::U64 if arm => format!("typeof {v} === \"bigint\""),
        Scalar::I64 | Scalar::U64 => {
            format!("(typeof {v} === \"bigint\" || typeof {v} === \"number\")")
        }
        _ => format!("typeof {v} === \"number\""),
    }
}

/// A string's arm test (§8).
fn str_test(v: &str) -> String {
    format!("typeof {v} === \"string\"")
}

/// An array's arm test (§8), of any element and length.
fn array_test(v: &str) -> String {
    format!("Array.isArray({v})")
}

/// Element `i` of a tuple's JS value `v`: an array's index, or the property
/// of a struct's object (§4), each read once.
fn elem_of(v: &str, fields: Option<&[String]>, i: usize) -> String {
    match fields {
        Some(names) => prop(v, &names[i]),
        None => format!("{v}[{i}]"),
    }
}

/// The check of a tuple's JS value (§10): an array of its length, or any
/// object for a struct.
fn tuple_check(v: &str, n: usize, fields: Option<&[String]>, what: &str) -> String {
    match fields {
        Some(_) => format!("$struct({v}, {what});"),
        None => format!("$tuple({v}, {n}, {what});"),
    }
}

/// A field's key in an object literal, where `__proto__` is an own
/// property only as a computed key.
fn field_key(name: &str) -> String {
    match name {
        "__proto__" => "[\"__proto__\"]".into(),
        _ if is_ident(name) => name.into(),
        _ => js_str(name),
    }
}

/// The JS literal of a niche on its wire type.
fn niche(s: Scalar, n: i64) -> String {
    match scalar_jv(s) {
        Jv::I64 => format!("{n}n"),
        _ => n.to_string(),
    }
}

impl<'a, 'b> Glue<'a, 'b> {
    pub fn new(l: &'b Layouts<'a>, f: &'b Forms, ir: &'a Ir, libs: Vec<&'a Ir>) -> Glue<'a, 'b> {
        Glue {
            l,
            f,
            ir,
            libs,
            validation: l.profile.validation,
            trusted_types: HashSet::new(),
            untrusted_types: HashSet::new(),
            helpers: Vec::new(),
            memo: HashMap::new(),
            modules: Vec::new(),
            classes: Vec::new(),
            tags: Vec::new(),
            n: 0,
            entries: Vec::new(),
            entry_memo: HashMap::new(),
            handles: Vec::new(),
            drops: Vec::new(),
            export_classes: Glue::collect_export_classes(ir),
            loops: false,
            ret: None,
            ret_used: false,
            nullable: HashSet::new(),
            allocn: false,
            talloc: false,
            lang_slots: false,
            convs: Vec::new(),
            lang_exports: Vec::new(),
            mono_targs: HashMap::new(),
        }
    }

    /// How a value a binding of `trust` receives lowers: `untrusted`
    /// validates only the untrusted ones (§10).
    pub(crate) fn mode(&self, trust: Trust) -> Mode {
        let trusted = trust == Trust::Trusted;
        Mode {
            checked: match self.validation {
                Validation::On => true,
                Validation::Untrusted => !trusted,
                Validation::Off => false,
            },
            unbox: false,
            trusted,
        }
    }

    /// The trust of a function or future type's values: trusted only when
    /// trusted bindings alone reach the type (§10).
    pub(crate) fn type_trust(&self, key: &str) -> Trust {
        if self.trusted_types.contains(key) && !self.untrusted_types.contains(key) {
            Trust::Trusted
        } else {
            Trust::Untrusted
        }
    }

    pub(crate) fn helper(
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
        self.helpers.push(src);
        Ok(name)
    }

    /// A pointer-sized wire value read as a JS number.
    pub(crate) fn num(&self, s: Space, w: &str) -> String {
        match self.f.ptr(s) {
            Jv::I64 => format!("Number({w})"),
            _ => w.to_string(),
        }
    }

    /// A JS number as a pointer-sized wire value.
    fn wire_ptr(&self, s: Space, v: &str) -> String {
        match self.f.ptr(s) {
            Jv::I64 => format!("BigInt({v})"),
            _ => v.to_string(),
        }
    }

    pub(crate) fn null_len(&self, s: Space) -> &'static str {
        match self.f.ptr(s) {
            Jv::I64 => "-1n",
            _ => "-1",
        }
    }

    // Declarations and their JS values.

    fn module_var(&mut self, spec: &str) -> String {
        let i = match self.modules.iter().position(|m| m == spec) {
            Some(i) => i,
            None => {
                self.modules.push(spec.to_string());
                self.modules.len() - 1
            }
        };
        format!("$m{i}")
    }

    /// The JS value of a declaration (§5): a member get on `globalThis`, or
    /// on the module's namespace through an export naming the declaration.
    pub(crate) fn decl_value(&mut self, loc: &Location) -> Result<String> {
        self.decl_expr(loc, None, prop)
    }

    /// [`Self::decl_value`] of a declaration of `lib`'s, in the JS names
    /// its lib gives it (§5).
    fn decl_value_in(&mut self, loc: &Location, lib: Option<usize>) -> Result<String> {
        self.decl_expr(loc, lib, prop)
    }

    /// [`Self::path_expr`] of a declaration: its path in JS names (§4). A
    /// module's head stays the name the export list has.
    fn decl_expr(
        &mut self,
        loc: &Location,
        lib: Option<usize>,
        member: fn(&str, &str) -> String,
    ) -> Result<String> {
        let module = loc.module.as_deref();
        let mut path = self.l.keys.symbols.js_path_in(module, &loc.path, lib);
        if module.is_some() {
            path[0].clone_from(&loc.path[0]);
        }
        self.path_expr(module, &path, member)
    }

    fn module_exports(&self, spec: &str) -> Vec<ExportName> {
        std::iter::once(self.ir)
            .chain(self.libs.iter().copied())
            .flat_map(|ir| &ir.items)
            .find_map(|d| match d {
                Decl::Module(m) if m.spec == spec => Some(m.exports.clone().unwrap_or_default()),
                _ => None,
            })
            .unwrap_or_default()
    }

    pub(crate) fn path_value(&mut self, module: Option<&str>, path: &[String]) -> Result<String> {
        self.path_expr(module, path, prop)
    }

    /// The path's value, reaching each segment past the first with `member`.
    fn path_expr(
        &mut self,
        module: Option<&str>,
        path: &[String],
        member: fn(&str, &str) -> String,
    ) -> Result<String> {
        let first = match module {
            None => prop("globalThis", &path[0]),
            Some(spec) => {
                let exports = self.module_exports(spec);
                let Some(e) = exports.iter().find(|e| e.name == path[0]) else {
                    return Err(Error::Import(format!(
                        "`{}` isn't exported by module {}",
                        path[0],
                        js_str(spec)
                    )));
                };
                let m = self.module_var(spec);
                prop(&m, e.alias.as_deref().unwrap_or(&e.name))
            }
        };
        Ok(path[1..].iter().fold(first, |b, s| member(&b, s)))
    }

    /// The variable holding the value a class check tests against, named in
    /// canonical spelling: the class, or `null` when its path doesn't hold
    /// a function (§8). The name is read in `lib`'s scope (§5), `None` for
    /// the IR's.
    pub(crate) fn class_value(&mut self, canonical: &str, lib: Option<usize>) -> Result<String> {
        let path = match text::parse_type(canonical) {
            Ok(Type::Named(r)) => r.path,
            _ => return Err(Error::Import(format!("`{canonical}` isn't a class path"))),
        };
        self.class_check(&path, lib)
    }

    pub(crate) fn class_check(&mut self, path: &Path, lib: Option<usize>) -> Result<String> {
        let cx = Context {
            lib,
            ..Context::default()
        };
        let symbols = &self.l.keys.symbols;
        let lib = symbols.lib_of(path, &cx);
        let loc = match symbols.resolve_decl(path, &cx) {
            Some((loc, TypeDecl::Class(_))) => loc,
            _ => {
                return Err(Error::Import(format!(
                    "`{}` doesn't name a class",
                    path.segments.join(".")
                )))
            }
        };
        self.located_class(&loc, lib)
    }

    /// The variable holding the value of the class at `loc`, read once at
    /// instantiation: `null` when its path doesn't hold a function (§8).
    fn located_class(&mut self, loc: &Location, lib: Option<usize>) -> Result<String> {
        let v = self.decl_expr(loc, lib, opt_prop)?;
        let i = match self.classes.iter().position(|c| *c == v) {
            Some(i) => i,
            None => {
                self.classes.push(v);
                self.classes.len() - 1
            }
        };
        Ok(format!("$cls{i}"))
    }

    // Wire → JS.

    /// `r` as a JS value, from its glue wire values `w` (plain names).
    pub fn lift(&mut self, r: &Repr, w: &[String]) -> Result<String> {
        if let Kind::Rec { .. } = r.kind {
            return self.lift(&self.l.rec(r)?, w);
        }
        let absent = if r.js_null { "null" } else { "undefined" };
        Ok(match &r.kind {
            Kind::Rec { .. } => unreachable!(),
            Kind::Unit | Kind::Never => "undefined".into(),
            Kind::Lit(l) => literal(l),
            Kind::Scalar(s) => lift_scalar(*s, &w[0]),
            Kind::NullScalar(s, ScalarNull::Niche(n)) => format!(
                "({} === {} ? {absent} : {})",
                w[0],
                niche(*s, *n),
                lift_scalar(*s, &w[0])
            ),
            Kind::NullScalar(s, ScalarNull::Present) => {
                format!("({} !== 0 ? {} : {absent})", w[0], lift_scalar(*s, &w[1]))
            }
            Kind::Str { carrier, nullable } => {
                let (s, f) = match carrier {
                    StrCarrier::Host | StrCarrier::Gc(Encoding::Wtf16) => {
                        return Ok(if *nullable {
                            format!("({} ?? {absent})", w[0])
                        } else {
                            w[0].clone()
                        })
                    }
                    StrCarrier::Linear(e) => (Space::Lang, *e),
                    StrCarrier::Gc(e) => (Space::Scratch, *e),
                };
                let lift = match f {
                    Encoding::Utf8 => "$liftUtf8",
                    Encoding::Wtf16 => "$liftWtf16",
                };
                let e = format!(
                    "{lift}({}, {}, {})",
                    s.js(),
                    self.num(s, &w[0]),
                    self.num(s, &w[1])
                );
                self.nullable_seq(*nullable, s, &w[1], e, absent)
            }
            // `T[]` is a fresh copy, except a host bigint, a primitive.
            Kind::Vec {
                elem,
                carrier: Carrier::Host,
                nullable,
                bigint: false,
                ..
            } => {
                let ta = typed_array(*elem);
                if *nullable {
                    format!("({w} == null ? {absent} : {ta}.from({w}))", w = w[0])
                } else {
                    format!("{ta}.from({})", w[0])
                }
            }
            // A host value is the JS value itself, the receiver's to keep; a
            // view is the language's own array, for the call.
            Kind::Vec {
                carrier: Carrier::Host,
                nullable,
                ..
            }
            | Kind::View {
                lend: Lend::Host,
                nullable,
                ..
            }
            | Kind::Array {
                carrier: Carrier::Host,
                nullable,
                ..
            } => {
                if *nullable {
                    format!("({} ?? {absent})", w[0])
                } else {
                    w[0].clone()
                }
            }
            Kind::Vec {
                carrier,
                nullable,
                bigint: true,
                ..
            } => {
                let s = Space::of(*carrier);
                let e = format!(
                    "$bigOf($liftVec({}, {}, {}, BigUint64Array))",
                    s.js(),
                    self.num(s, &w[0]),
                    self.num(s, &w[1]),
                );
                self.nullable_seq(*nullable, s, &w[1], e, absent)
            }
            Kind::Vec {
                elem,
                carrier,
                nullable,
                ..
            } => {
                let s = Space::of(*carrier);
                let e = format!(
                    "$liftVec({}, {}, {}, {})",
                    s.js(),
                    self.num(s, &w[0]),
                    self.num(s, &w[1]),
                    typed_array(*elem)
                );
                self.nullable_seq(*nullable, s, &w[1], e, absent)
            }
            Kind::Array {
                elem,
                carrier,
                nullable,
            } => {
                let s = Space::of(*carrier);
                let h = self.array_lift(elem, s)?;
                let len = w.last().unwrap();
                let e = format!("{h}({})", w.join(", "));
                self.nullable_seq(*nullable, s, len, e, absent)
            }
            Kind::Tuple {
                elems,
                nullable,
                fields,
            } => {
                let mut at = usize::from(*nullable);
                let mut parts = Vec::new();
                for e in elems {
                    let n = self.f.jsw(e)?.len();
                    parts.push(self.lift(e, &w[at..at + n])?);
                    at += n;
                }
                let t = self.tuple_value(elems, fields.as_deref(), &parts)?;
                if *nullable {
                    format!("({} !== 0 ? {t} : {absent})", w[0])
                } else {
                    t
                }
            }
            Kind::Enum { layout, nullable } => match &layout.shape {
                Shape::Carrier(c) if *nullable => {
                    format!("({} !== 0 ? {} : {absent})", w[0], lift_scalar(*c, &w[1]))
                }
                Shape::Carrier(c) => lift_scalar(*c, &w[0]),
                _ => {
                    let h = self.enum_lift(layout)?;
                    let e = format!("{h}({})", w.join(", "));
                    if *nullable {
                        format!("({} === 0 ? {absent} : {e})", w[0])
                    } else {
                        e
                    }
                }
            },
            // JS sees the promise of a future the language holds.
            Kind::Host {
                of: Host::Future { .. },
                nullable,
            } => {
                if *nullable {
                    format!("($promise({}) ?? {absent})", w[0])
                } else {
                    format!("$promise({})", w[0])
                }
            }
            // An erased `T` is its JS value: a box, a host reference or a
            // wrapper (§13), with `ref.null` as `undefined` under
            // `box-none = null`, else as `null` like a box's. Validation
            // catches a raw language object.
            Kind::Erased { .. } => {
                let v = if self.l.profile.handles != Carrier::Linear
                    && self.l.profile.validation != Validation::Off
                {
                    format!("$erased({})", w[0])
                } else {
                    w[0].clone()
                };
                if self.null_none() {
                    format!("({v} ?? {absent})")
                } else {
                    v
                }
            }
            // Under `box-none = null`, a box's none is `ref.null`, written
            // as the node's default, and the `Unit` box is `ref.null` too.
            Kind::Host {
                of: Host::Box(inner),
                ..
            } if self.null_none() && inner.kind == Kind::Unit => "undefined".into(),
            Kind::Host {
                of: Host::Box(_),
                nullable: true,
            } if self.null_none() => format!("({} ?? {absent})", w[0]),
            // Under `box-none = unit`, a box is faithful, except that a
            // `T!` writes the unit box, the language's none, as
            // `null` (§13).
            Kind::Host {
                of: Host::Box(_), ..
            } if r.js_null => format!("({w} === undefined ? null : {w})", w = w[0]),
            Kind::Host {
                of: Host::Box(_), ..
            } => w[0].clone(),
            // `Any` holds both empties, so an `Any!` is the value as it is.
            Kind::Host { of, nullable } => {
                if *nullable && !(*of == Host::Any && r.js_null) {
                    format!("({} ?? {absent})", w[0])
                } else {
                    w[0].clone()
                }
            }
            Kind::View {
                elem,
                nullable,
                lend: Lend::Memory,
                ..
            } => self.view(*elem, *nullable, w, false, absent),
            Kind::View { .. } => return self.lift(&r.lent().unwrap(), w),
            Kind::Handle {
                class, nullable, ..
            } => {
                let e = self.wrap_class(class, &w[0])?;
                self.nullable_handle(*nullable, &w[0], e, absent)
            }
            Kind::Fn {
                provided: Some(_),
                nullable,
                ..
            } => {
                let h = self.fn_wrap(r)?;
                self.nullable_handle(*nullable, &w[0], format!("{h}({})", w[0]), absent)
            }
            Kind::Fn { nullable, .. } => {
                if *nullable {
                    format!("({} ?? {absent})", w[0])
                } else {
                    w[0].clone()
                }
            }
        })
    }

    /// A tuple's JS value of its elements' `vals`: an array, or a struct's
    /// fresh object, set in order, which a field that is `undefined` is
    /// left out of (§4).
    fn tuple_value(
        &mut self,
        elems: &[Repr],
        fields: Option<&[String]>,
        vals: &[String],
    ) -> Result<String> {
        let Some(names) = fields else {
            return Ok(format!("[{}]", vals.join(", ")));
        };
        let object = |vals: &[String]| {
            let fs: Vec<String> = names
                .iter()
                .zip(vals)
                .map(|(n, v)| format!("{}: {v}", field_key(n)))
                .collect();
            match fs.is_empty() {
                true => "{}".into(),
                false => format!("{{ {} }}", fs.join(", ")),
            }
        };
        let skips: Vec<bool> = elems.iter().map(may_be_undefined).collect();
        let Some(first) = skips.iter().position(|s| *s) else {
            return Ok(object(vals));
        };
        let key = format!("struct {names:?} {skips:?}");
        let h = self.helper(key, |_, name| {
            let ps: Vec<String> = (0..names.len()).map(|i| format!("f{i}")).collect();
            let mut b = Body::default();
            b.line(format!("const o = {};", object(&ps[..first])));
            for ((n, p), skip) in names.iter().zip(&ps).zip(&skips).skip(first) {
                let set = match n.as_str() {
                    "__proto__" => format!(
                        "Object.defineProperty(o, {}, {{ value: {p}, writable: true, enumerable: true, configurable: true }});",
                        js_str(n)
                    ),
                    _ => format!("{} = {p};", prop("o", n)),
                };
                b.line(match skip {
                    true => format!("if ({p} !== undefined) {set}"),
                    false => set,
                });
            }
            b.line("return o;");
            Ok(b.finish(&format!("function {name}({})", ps.join(", "))))
        })?;
        Ok(format!("{h}({})", vals.join(", ")))
    }

    /// A typed array over the language's memory (§11). An `unshared` one
    /// is a copy when the memory is shared.
    fn view(
        &self,
        elem: Scalar,
        nullable: bool,
        w: &[String],
        unshared: bool,
        absent: &str,
    ) -> String {
        let e = format!(
            "$view({}, {}, {}, {unshared})",
            typed_array(elem),
            self.num(Space::Lang, &w[0]),
            self.num(Space::Lang, &w[1])
        );
        self.nullable_seq(nullable, Space::Lang, &w[1], e, absent)
    }

    /// A nullable handle is `0` in linear and `null` otherwise (§14).
    fn nullable_handle(&self, nullable: bool, w: &str, e: String, absent: &str) -> String {
        if !nullable {
            return e;
        }
        let null = match self.l.profile.handles {
            Carrier::Linear => self.wire_ptr_lit(Space::Lang, "0".into()),
            _ => "null".into(),
        };
        format!("({w} === {null} ? {absent} : {e})")
    }

    fn nullable_seq(&self, nullable: bool, s: Space, len: &str, e: String, absent: &str) -> String {
        if nullable {
            format!("({len} === {} ? {absent} : {e})", self.null_len(s))
        } else {
            e
        }
    }

    /// The bridge module's conversion of a GC value held externalized in
    /// the language's table, by index: `$B.c{i}` reads it into scratch,
    /// `$B.d{i}` writes it back.
    pub(crate) fn conv(&mut self, r: &Repr) -> usize {
        match self.convs.iter().position(|c| c == r) {
            Some(i) => i,
            None => {
                self.convs.push(r.clone());
                self.convs.len() - 1
            }
        }
    }

    /// Reads an element's glue wire values from memory, converting GC
    /// values out of the table when `convert`, else leaving them unread.
    pub(crate) fn load_elem(
        &mut self,
        b: &mut Body,
        s: Space,
        e: &crate::form::Elem,
        convert: bool,
    ) -> Vec<String> {
        let mut out = Vec::new();
        for st in &e.stores {
            match *st {
                Store::Conv { idx, n, conv } if convert => {
                    let i = self.conv(&e.convs[conv as usize]);
                    let v = b.bind(format!("$B.c{i}({}.table.get(x + {idx}))", s.js()));
                    if n == 1 {
                        out.push(v);
                    } else {
                        out.extend((0..n).map(|j| format!("{v}[{j}]")));
                    }
                }
                Store::Conv { n, .. } => {
                    out.extend((0..n).map(|_| "undefined".to_string()));
                }
                Store::Arm { off, ref arms, .. } => {
                    let arm = Store::Num { off, num: Num::I32 };
                    let read = self.load(b, s, &arm);
                    let a = b.bind(read);
                    out.push(a.clone());
                    // Only the arm's own payload is read; the others are zero.
                    for arm in arms {
                        let on = format!("{a} === {}", arm.index);
                        for (st, zeros) in &arm.values {
                            let zero: Vec<&str> = zeros.iter().map(|j| j.zero()).collect();
                            match *st {
                                Store::Conv { idx, n, conv } if convert => {
                                    let i = self.conv(&e.convs[conv as usize]);
                                    let read = format!("$B.c{i}({}.table.get(x + {idx}))", s.js());
                                    if n == 1 {
                                        out.push(b.bind(format!("{on} ? {read} : {}", zero[0])));
                                    } else {
                                        let v = b
                                            .bind(format!("{on} ? {read} : [{}]", zero.join(", ")));
                                        out.extend((0..n).map(|j| format!("{v}[{j}]")));
                                    }
                                }
                                Store::Conv { n, .. } => {
                                    out.extend((0..n).map(|_| "undefined".to_string()));
                                }
                                _ => {
                                    let read = self.load(b, s, st);
                                    out.push(b.bind(format!("{on} ? {read} : {}", zero[0])));
                                }
                            }
                        }
                    }
                }
                _ => out.push(self.load(b, s, st)),
            }
        }
        out
    }

    /// Writes an element's glue wire values to memory, converting GC values
    /// into the table.
    fn store_elem(&mut self, b: &mut Body, s: Space, e: &crate::form::Elem, w: &[String]) {
        let mut at = 0;
        for st in &e.stores {
            match *st {
                Store::Conv { idx, n, conv } => {
                    let i = self.conv(&e.convs[conv as usize]);
                    let args = w[at..at + n as usize].join(", ");
                    b.line(format!("{}.table.set(x + {idx}, $B.d{i}({args}));", s.js()));
                    at += n as usize;
                }
                Store::Arm {
                    off,
                    ref slots,
                    ref arms,
                } => {
                    let a = w[at].clone();
                    at += 1;
                    self.store(b, s, &Store::Num { off, num: Num::I32 }, &a);
                    // Unused slots are zero or null (§8).
                    for st in slots {
                        let zero = match st {
                            Store::Num { num: Num::I64, .. } => "0n",
                            Store::Num { .. } => "0",
                            _ => "null",
                        };
                        self.store(b, s, st, zero);
                    }
                    for arm in arms {
                        let n: usize = arm.values.iter().map(|(_, z)| z.len()).sum();
                        b.open(format!("if ({a} === {}) {{", arm.index));
                        let mut k = at;
                        for (st, zeros) in &arm.values {
                            match *st {
                                Store::Conv { idx, conv, .. } => {
                                    let i = self.conv(&e.convs[conv as usize]);
                                    let args = w[k..k + zeros.len()].join(", ");
                                    b.line(format!(
                                        "{}.table.set(x + {idx}, $B.d{i}({args}));",
                                        s.js()
                                    ));
                                }
                                _ => self.store(b, s, st, &w[k]),
                            }
                            k += zeros.len();
                        }
                        b.close("}");
                        at += n;
                    }
                }
                _ => {
                    self.store(b, s, st, &w[at]);
                    at += 1;
                }
            }
        }
    }

    /// Reads one glue wire value from memory.
    fn load(&self, b: &mut Body, s: Space, st: &Store) -> String {
        let e = match *st {
            Store::Num { off, num } => format!("dv.get{}(o + {off}, true)", num.dv()),
            Store::Niche { off, num, niche } => {
                let n = if num == Num::I64 {
                    format!("{niche}n")
                } else {
                    niche.to_string()
                };
                format!(
                    "(dv.getUint8(o + {off}) ? dv.get{}(o + {}, true) : {n})",
                    num.dv(),
                    off + 1
                )
            }
            Store::Flag { off } => format!("dv.getUint8(o + {off})"),
            Store::Ref { idx } => format!("{}.table.get(x + {idx})", s.js()),
            Store::Conv { .. } | Store::Arm { .. } => unreachable!("read by load_elem"),
        };
        b.bind(e)
    }

    fn store(&self, b: &mut Body, s: Space, st: &Store, w: &str) {
        match *st {
            Store::Num { off, num } => b.line(format!("dv.set{}(o + {off}, {w}, true);", num.dv())),
            Store::Niche { off, num, niche } => {
                let n = if num == Num::I64 {
                    format!("{niche}n")
                } else {
                    niche.to_string()
                };
                let zero = if num == Num::I64 { "0n" } else { "0" };
                b.open(format!("if ({w} === {n}) {{"));
                b.line(format!("dv.setUint8(o + {off}, 0);"));
                b.line(format!(
                    "dv.set{}(o + {}, {zero}, true);",
                    num.dv(),
                    off + 1
                ));
                b.close("} else {");
                b.depth += 1;
                b.line(format!("dv.setUint8(o + {off}, 1);"));
                b.line(format!("dv.set{}(o + {}, {w}, true);", num.dv(), off + 1));
                b.close("}");
            }
            Store::Flag { off } => b.line(format!("dv.setUint8(o + {off}, {w});")),
            Store::Ref { idx } => b.line(format!("{}.table.set(x + {idx}, {w});", s.js())),
            Store::Conv { .. } | Store::Arm { .. } => unreachable!("written by store_elem"),
        }
    }

    fn array_lift(&mut self, elem: &Repr, s: Space) -> Result<String> {
        let key = format!("alift {s:?} {:?}", elem);
        let e = self.f.elem(elem, s)?;
        let elem = elem.clone();
        self.helper(key, move |g, name| {
            let mut b = Body::default();
            let mut ps = Vec::new();
            if e.size > 0 {
                ps.push("p");
            }
            if e.refs > 0 {
                ps.push("x0");
            }
            ps.push("len");
            if e.size > 0 {
                b.line(format!("const base = {};", g.num(s, "p")));
            }
            b.line(format!("const n = {};", g.num(s, "len")));
            b.line("const out = new Array(n);");
            b.open("for (let i = 0; i < n; i++) {");
            if e.size > 0 {
                b.line(format!("const dv = {}.dv();", s.js()));
                b.line(format!("const o = base + i * {};", e.size));
            }
            if e.refs > 0 {
                b.line(format!("const x = x0 + i * {};", e.refs));
            }
            // Converted elements pass through scratch, one at a time.
            let conv = !e.convs.is_empty();
            if conv {
                b.line("const m = $S.mark();");
                b.open("try {");
            }
            let w = g.load_elem(&mut b, s, &e, true);
            let v = g.lift(&elem, &w)?;
            b.line(format!("out[i] = {v};"));
            if conv {
                b.close("} finally {");
                b.depth += 1;
                b.line("$S.reset(m);");
                b.close("}");
            }
            b.close("}");
            b.line("return out;");
            Ok(b.finish(&format!("function {name}({})", ps.join(", "))))
        })
    }

    fn enum_lift(&mut self, e: &Rc<EnumLayout>) -> Result<String> {
        let key = format!("elift {}", e.id());
        let e = e.clone();
        self.helper(key, move |g, name| {
            let mut b = Body::default();
            let gc = g.f.enum_has_gc(&e);
            let slots: Vec<String> = match &e.shape {
                Shape::Payload { slots } if !gc => {
                    (0..slots.len()).map(|i| format!("s{i}")).collect()
                }
                Shape::Payload { .. } => {
                    let mut n = 0;
                    for a in &e.arms {
                        for p in &a.payload {
                            n += g.f.jsw(p)?.len();
                        }
                    }
                    (0..n).map(|i| format!("s{i}")).collect()
                }
                _ => Vec::new(),
            };
            let mut ps = vec!["arm".to_string()];
            ps.extend(slots.iter().cloned());
            b.open("switch (arm) {");
            let mut region = 0;
            for a in &e.arms {
                let ws = g.arm_wire(&e, a, gc, &mut region)?;
                let ws: Vec<String> = ws.iter().map(|i| slots[*i].clone()).collect();
                b.open(format!("case {}: {{", a.index));
                let v = g.arm_value(&e, a, &ws)?;
                b.line(format!("return {v};"));
                b.close("}");
            }
            b.close("}");
            b.line(format!(
                "throw new TypeError({});",
                js_str(&format!("an invalid `{}` arm", e.path))
            ));
            Ok(b.finish(&format!("function {name}({})", ps.join(", "))))
        })
    }

    /// The glue wire indices of an arm's payload: its slots, or (for an enum
    /// with a GC payload) its own region.
    pub(crate) fn arm_wire(
        &self,
        _e: &EnumLayout,
        a: &ArmLayout,
        gc: bool,
        region: &mut usize,
    ) -> Result<Vec<usize>> {
        if gc {
            let mut n = 0;
            for p in &a.payload {
                n += self.f.jsw(p)?.len();
            }
            let out = (*region..*region + n).collect();
            *region += n;
            Ok(out)
        } else {
            Ok(a.slots.clone())
        }
    }

    /// An arm's JS value, from its payload's glue wire values.
    fn arm_value(&mut self, e: &EnumLayout, a: &ArmLayout, w: &[String]) -> Result<String> {
        if a.payload.is_empty() {
            if e.origin == Origin::Nested {
                return Ok("null".into());
            }
            return Ok(match a.js.literal() {
                Some(l) => literal(l),
                None => format!(
                    "(() => {{ throw new TypeError({}); }})()",
                    js_str(&format!("`{}.{}` has no JS value", e.path, a.name))
                ),
            });
        }
        let mut at = 0;
        let mut vals = Vec::new();
        for p in &a.payload {
            let n = self.f.jsw(p)?.len();
            vals.push(self.lift(p, &w[at..at + n])?);
            at += n;
        }
        Ok(if vals.len() == 1 {
            vals.pop().unwrap()
        } else {
            format!("[{}]", vals.join(", "))
        })
    }

    // JS → wire.

    /// `v` (a plain name) as `r`'s glue wire values, validated, allocating
    /// in the language's space on the cleanup list `cx`.
    pub fn lower(&mut self, b: &mut Body, r: &Repr, v: &str, m: Mode) -> Result<Vec<String>> {
        if let Kind::Rec { .. } = r.kind {
            return self.lower(b, &self.l.rec(r)?, v, m);
        }
        let what = js_str(&r.ty);
        // A `T!`'s none is `null` alone: `undefined` is a `T` or nothing
        // (§9).
        if r.js_null && m.checked && !holds_undefined(r) {
            b.line(format!("if ({v} === undefined) $fail({what}, {v});"));
        }
        // A non-allocating lowering runs without a cleanup list.
        let cx = if lowers_alloc(r) { "cx" } else { "null" };
        Ok(match &r.kind {
            Kind::Unit | Kind::Never => Vec::new(),
            // No wire value carries a literal, so an untrusted binding's is compared
            // in every setting.
            Kind::Lit(l) => {
                if m.checked || !m.trusted {
                    b.line(format!("if ({v} !== {}) $fail({what}, {v});", literal(l)));
                }
                Vec::new()
            }
            Kind::Scalar(s) => vec![b.bind(lower_scalar(*s, v, m))],
            Kind::NullScalar(s, ScalarNull::Niche(n)) => vec![b.bind(format!(
                "({v} == null ? {} : {})",
                niche(*s, *n),
                lower_scalar(*s, v, m)
            ))],
            Kind::NullScalar(s, ScalarNull::Present) => {
                let zero = scalar_jv(*s).zero();
                vec![
                    b.bind(format!("({v} == null ? 0 : 1)")),
                    b.bind(format!(
                        "({v} == null ? {zero} : {})",
                        lower_scalar(*s, v, m)
                    )),
                ]
            }
            Kind::Str { carrier, nullable } => {
                // An encoded string is measured, so even trusted it's
                // made a string first. A host one is the value itself.
                let check = match (m.checked, carrier) {
                    (true, _) => format!("$str({v})"),
                    (false, StrCarrier::Host) => v.to_string(),
                    (false, _) => format!("$ustr({v})"),
                };
                let (s, enc) = match carrier {
                    StrCarrier::Host | StrCarrier::Gc(Encoding::Wtf16) => {
                        return Ok(vec![b.bind(if *nullable {
                            format!("({v} == null ? null : {check})")
                        } else {
                            check
                        })])
                    }
                    StrCarrier::Linear(e) => (Space::Lang, *e),
                    StrCarrier::Gc(e) => (Space::Scratch, *e),
                };
                let f = match enc {
                    Encoding::Utf8 => "$lowerUtf8",
                    Encoding::Wtf16 => "$lowerWtf16",
                };
                let e = format!("{f}({}, {check}, {cx})", s.js());
                self.seq_lower(b, *nullable, s, v, e)
            }
            Kind::Vec {
                carrier: Carrier::Host,
                nullable,
                ..
            } => {
                let e = host_vec(r, v, m);
                vec![b.bind(if *nullable {
                    format!("({v} == null ? null : {e})")
                } else {
                    e
                })]
            }
            Kind::Vec {
                carrier,
                nullable,
                bigint: true,
                ..
            } => {
                let check = typed_check(r, v, m);
                let s = Space::of(*carrier);
                let e = format!(
                    "$lowerVec({}, $bigLimbs({check}), BigUint64Array, {cx})",
                    s.js()
                );
                self.seq_lower(b, *nullable, s, v, e)
            }
            Kind::Array {
                elem,
                carrier: Carrier::Host,
                nullable,
            } => {
                let h = self.host_array(elem, m)?;
                vec![b.bind(if *nullable {
                    format!("({v} == null ? null : {h}({v}))")
                } else {
                    format!("{h}({v})")
                })]
            }
            Kind::Vec {
                elem,
                carrier,
                nullable,
                ..
            } => {
                let s = Space::of(*carrier);
                let ta = typed_array(*elem);
                let check = typed_check(r, v, m);
                let e = format!("$lowerVec({}, {check}, {ta}, {cx})", s.js());
                self.seq_lower(b, *nullable, s, v, e)
            }
            Kind::Array {
                elem,
                carrier,
                nullable,
            } => {
                let s = Space::of(*carrier);
                let h = self.array_lower(elem, s, m)?;
                let jsw = self.f.jsw(r)?;
                let n = jsw.len();
                let t = if *nullable {
                    let mut zeros: Vec<&str> = jsw[..n - 1].iter().map(|j| j.zero()).collect();
                    zeros.push(self.null_len(s));
                    b.bind(format!(
                        "({v} == null ? [{}] : {h}({v}, {cx}))",
                        zeros.join(", ")
                    ))
                } else {
                    b.bind(format!("{h}({v}, {cx})"))
                };
                (0..n).map(|i| format!("{t}[{i}]")).collect()
            }
            Kind::Tuple {
                elems,
                nullable,
                fields,
            } => {
                let fields = fields.as_deref();
                let jsw = self.f.jsw(r)?;
                if *nullable {
                    let outs: Vec<String> = jsw.iter().map(|_| b.fresh()).collect();
                    let mut zeros = Vec::new();
                    self.absent(r, &mut zeros)?;
                    b.line(format!(
                        "let {};",
                        outs.iter()
                            .zip(&zeros)
                            .map(|(o, z)| format!("{o} = {z}"))
                            .collect::<Vec<_>>()
                            .join(", ")
                    ));
                    b.open(format!("if ({v} != null) {{"));
                    let inner = self.tuple_lower(b, elems, fields, v, &what, m)?;
                    b.line(format!("{} = 1;", outs[0]));
                    for (o, w) in outs[1..].iter().zip(inner) {
                        b.line(format!("{o} = {w};"));
                    }
                    b.close("}");
                    outs
                } else {
                    self.tuple_lower(b, elems, fields, v, &what, m)?
                }
            }
            Kind::Enum { layout, nullable } => match &layout.shape {
                Shape::Carrier(c) if *nullable => {
                    let zero = scalar_jv(*c).zero();
                    vec![
                        b.bind(format!("({v} == null ? 0 : 1)")),
                        b.bind(format!(
                            "({v} == null ? {zero} : {})",
                            lower_scalar(*c, v, m)
                        )),
                    ]
                }
                Shape::Carrier(c) => vec![b.bind(lower_scalar(*c, v, m))],
                Shape::Index => {
                    let h = self.enum_lower(layout, m)?;
                    vec![b.bind(if *nullable {
                        let none = self.enum_none(r, layout, v, m)?;
                        format!("({none} ? 0 : {h}({v}, {cx}))")
                    } else {
                        format!("{h}({v}, {cx})")
                    })]
                }
                Shape::Payload { .. } => {
                    let h = self.enum_lower(layout, m)?;
                    let jsw = self.f.jsw(r)?;
                    let t = if *nullable {
                        let zeros: Vec<&str> = jsw.iter().map(|j| j.zero()).collect();
                        let none = self.enum_none(r, layout, v, m)?;
                        b.bind(format!(
                            "({none} ? [{}] : {h}({v}, {cx}))",
                            zeros.join(", ")
                        ))
                    } else {
                        b.bind(format!("{h}({v}, {cx})"))
                    };
                    (0..jsw.len()).map(|i| format!("{t}[{i}]")).collect()
                }
            },
            Kind::Host {
                of: Host::Future { value, .. },
                nullable,
            } => {
                let e = match never_check(value) {
                    Some(check) => format!("$future({v}, {check})"),
                    None => format!("$future({v})"),
                };
                vec![b.bind(if *nullable {
                    format!("({v} == null ? null : {e})")
                } else {
                    e
                })]
            }
            Kind::Host {
                of: Host::Box(inner),
                ..
            } if inner.kind == Kind::Unit => vec![b.bind(self.none().into())],
            // A box is the host value as it is: only `tw:unbox` tests it.
            // Under `box-none = null`, both empties are `ref.null`.
            Kind::Host {
                of: of @ Host::Box(_),
                nullable,
            } => vec![b.bind(
                if *nullable && (m.unbox || self.null_none()) && !of.nested() {
                    format!("({v} ?? null)")
                } else {
                    v.to_string()
                },
            )],
            Kind::Host { of, nullable } => {
                let check = if !m.checked {
                    v.to_string()
                } else {
                    match of {
                        of if of.symbol() => format!("$symbol({v}, {what})"),
                        Host::Class { path, lib, .. } if self.type_alts(path, *lib).is_some() => {
                            let alts = self.type_alts(path, *lib).expect("checked");
                            let t = self.instance_test(&alts, v, true)?;
                            format!("$tested({v}, {t}, {what})")
                        }
                        Host::Class {
                            path,
                            lib,
                            interface: false,
                            ..
                        } => {
                            let c = self.class_value(path, *lib)?;
                            format!("$instance({v}, {c}, {what})")
                        }
                        Host::Any => v.to_string(),
                        _ => format!("$some({v}, {what})"),
                    }
                };
                vec![b.bind(if *nullable && !(*of == Host::Any && r.js_null) {
                    format!("({v} == null ? null : {check})")
                } else {
                    check
                })]
            }
            Kind::Handle {
                class, nullable, ..
            } => {
                let reg = self.class_handles()?;
                let c = self.class_var(class)?;
                let e = format!("{reg}.unwrap({v}, {c}, {what})");
                vec![b.bind(self.nullable_unwrap(*nullable, v, e))]
            }
            Kind::Fn {
                provided: Some(_),
                nullable,
                ..
            } => {
                let reg = self.fn_handles(&Self::fn_name(r));
                let e = format!("{reg}.unwrap({v}, Function, {what})");
                vec![b.bind(self.nullable_unwrap(*nullable, v, e))]
            }
            Kind::Fn { nullable, .. } => {
                let check = if m.checked {
                    format!("$fn({v}, {what})")
                } else {
                    v.to_string()
                };
                vec![b.bind(if *nullable {
                    format!("({v} == null ? null : {check})")
                } else {
                    check
                })]
            }
            Kind::Erased { nullable } => {
                vec![
                    b.bind(if *nullable && !r.js_null && m.unbox || self.null_none() {
                        format!("({v} ?? null)")
                    } else {
                        v.to_string()
                    }),
                ]
            }
            _ => return unsupported(format!("`{}`", r.ty)),
        })
    }

    fn null_none(&self) -> bool {
        self.l.profile.box_none == BoxNone::Null
    }

    /// A box's none, as JS passes it to Wasm.
    fn none(&self) -> &'static str {
        if self.null_none() {
            "null"
        } else {
            "undefined"
        }
    }

    fn nullable_unwrap(&self, nullable: bool, v: &str, e: String) -> String {
        if !nullable {
            return e;
        }
        let null = match self.l.profile.handles {
            Carrier::Linear => self.wire_ptr_lit(Space::Lang, "0".into()),
            _ => "null".into(),
        };
        format!("({v} == null ? {null} : {e})")
    }

    /// A JS array as a host `arr<T>`: a fresh array of the JS values of
    /// `T` (§12).
    fn host_array(&mut self, elem: &Repr, m: Mode) -> Result<String> {
        let key = format!("ahost {} {:?}", m.key(), elem);
        let elem = elem.clone();
        self.helper(key, move |g, name| {
            let mut b = Body::default();
            // Trusted, an element is the value it is, unless it holds an
            // array of its own to copy.
            if !m.checked && !holds_array(&elem) {
                b.line("return v.slice();");
                return Ok(b.finish(&format!("function {name}(v)")));
            }
            let from = if m.checked {
                let what = js_str(&format!("{}[]", elem.ty));
                b.line(format!("$array(v, {what});"));
                b.line("const out = new Array(v.length);");
                "v"
            } else {
                b.line("const out = v.slice();");
                "out"
            };
            b.open(format!("for (let i = 0; i < {from}.length; i++) {{"));
            b.line(format!("const e = {from}[i];"));
            let e = g.host_value(&mut b, &elem, "e", m)?;
            b.line(format!("out[i] = {e};"));
            b.close("}");
            b.line("return out;");
            Ok(b.finish(&format!("function {name}(v)")))
        })
    }

    /// `v` (a plain name) as the JS value of `r` that a host array holds,
    /// at any depth: tested against `r` when checked, with each array in
    /// it a fresh copy, so the receiver owns the whole value (§12). An
    /// empty stays the one it is.
    fn host_value(&mut self, b: &mut Body, r: &Repr, v: &str, m: Mode) -> Result<String> {
        if let Kind::Rec { .. } = r.kind {
            return self.host_value(b, &self.l.rec(r)?, v, m);
        }
        let none = if r.js_null && m.checked {
            format!("{v} === null")
        } else {
            format!("{v} == null")
        };
        let opt = |nullable: bool, e: String| match nullable {
            true => format!("{none} ? {v} : {e}"),
            false => e,
        };
        // Scalars and strings normalize as they validate.
        let norm = |s: Scalar| lift_scalar(s, &lower_scalar(s, v, m));
        Ok(match &r.kind {
            Kind::Lit(l) => {
                if m.checked || !m.trusted {
                    let what = js_str(&r.ty);
                    b.line(format!("if ({v} !== {}) $fail({what}, {v});", literal(l)));
                }
                v.to_string()
            }
            Kind::Scalar(s) if m.checked => norm(*s),
            Kind::NullScalar(s, _) if m.checked => opt(true, norm(*s)),
            Kind::Str { nullable, .. } if m.checked => opt(*nullable, format!("$str({v})")),
            Kind::Vec {
                nullable,
                bigint: false,
                ..
            } => opt(*nullable, host_vec(r, v, m)),
            Kind::Array { elem, nullable, .. } => {
                let h = self.host_array(elem, m)?;
                opt(*nullable, format!("{h}({v})"))
            }
            Kind::Tuple { nullable, .. } => {
                let h = self.host_tuple(r, m)?;
                opt(*nullable, format!("{h}({v})"))
            }
            Kind::Enum { layout, nullable } => match &layout.shape {
                // A carrier enum is its carrier.
                Shape::Carrier(c) if m.checked => opt(*nullable, norm(*c)),
                // Trusted, an enum is dispatched only for an array to copy.
                Shape::Payload { .. } if m.checked || holds_array(r) => {
                    let h = self.enum_host(layout, m)?;
                    if *nullable {
                        let none = self.enum_none(r, layout, v, m)?;
                        format!("{none} ? {v} : {h}({v})")
                    } else {
                        format!("{h}({v})")
                    }
                }
                _ => self.host_tested(b, r, v, m)?,
            },
            _ => self.host_tested(b, r, v, m)?,
        })
    }

    /// `v` itself, a value with nothing in it to convert, tested as `r`
    /// when checked.
    fn host_tested(&mut self, b: &mut Body, r: &Repr, v: &str, m: Mode) -> Result<String> {
        if m.checked {
            let t = self.value_test(r, v)?;
            if t != "true" {
                b.line(format!("if (!({t})) $fail({}, {v});", js_str(&r.ty)));
            }
        }
        Ok(v.to_string())
    }

    /// A JS array as a tuple a host array holds: a fresh array of its
    /// fields' JS values. A struct's is a fresh object of them.
    fn host_tuple(&mut self, r: &Repr, m: Mode) -> Result<String> {
        let key = format!("thost {} {:?}", m.key(), r);
        let r = r.clone();
        self.helper(key, move |g, name| {
            let Kind::Tuple { elems, fields, .. } = &r.kind else {
                unreachable!("a tuple");
            };
            let mut b = Body::default();
            let v = g.host_fields(&mut b, elems, fields.as_deref(), "v", &js_str(&r.ty), m)?;
            b.line(format!("return {v};"));
            Ok(b.finish(&format!("function {name}(v)")))
        })
    }

    /// The fields of a tuple, or of an arm with several payloads, as a
    /// fresh array of their JS values, or as a struct's fresh object under
    /// its `names`.
    fn host_fields(
        &mut self,
        b: &mut Body,
        fields: &[Repr],
        names: Option<&[String]>,
        v: &str,
        what: &str,
        m: Mode,
    ) -> Result<String> {
        if m.checked {
            b.line(tuple_check(v, fields.len(), names, what));
        }
        let mut out = Vec::new();
        for (i, f) in fields.iter().enumerate() {
            let x = b.bind(elem_of(v, names, i));
            out.push(self.host_value(b, f, &x, m)?);
        }
        self.tuple_value(fields, names, &out)
    }

    /// A payload enum's JS value in a host array: its arm's payload,
    /// dispatched as `enum_lower` dispatches it. An arm a `@js` entry or
    /// the `@fallback` takes is the value itself (§13).
    fn enum_host(&mut self, e: &Rc<EnumLayout>, m: Mode) -> Result<String> {
        let key = format!("ehost {} {}", m.key(), e.id());
        let e = e.clone();
        self.helper(key, move |g, name| {
            let b = g.enum_dispatch(&e, |g, b, route| {
                let a = Self::leaf(&e, route).1;
                match a.payload.as_slice() {
                    _ if a.fallback || !a.js.is_empty() => Ok("v".into()),
                    [] => Ok("v".into()),
                    [p] => g.host_value(b, p, "v", m),
                    ps => g.host_fields(b, ps, None, "v", &js_str(&a.name), m),
                }
            })?;
            Ok(b.finish(&format!("function {name}(v)")))
        })
    }

    fn wire_ptr_lit(&self, s: Space, z: String) -> String {
        match self.f.ptr(s) {
            Jv::I64 => format!("{z}n"),
            _ => z,
        }
    }

    fn seq_lower(
        &mut self,
        b: &mut Body,
        nullable: bool,
        s: Space,
        v: &str,
        e: String,
    ) -> Vec<String> {
        let t = if nullable {
            b.bind(format!("({v} == null ? [0, -1] : {e})"))
        } else {
            b.bind(e)
        };
        vec![
            b.bind(self.wire_ptr(s, &format!("{t}[0]"))),
            b.bind(self.wire_ptr(s, &format!("{t}[1]"))),
        ]
    }

    /// The glue wire values standing in for `r` in an absent tuple: zeros,
    /// but for a GC WTF-16 `str`, whose wire is a non-null reference the
    /// bridge makes of a JS string.
    fn absent(&self, r: &Repr, out: &mut Vec<&'static str>) -> Result<()> {
        match &r.kind {
            Kind::Tuple {
                elems, nullable, ..
            } => {
                if *nullable {
                    out.push("0");
                }
                for e in elems {
                    self.absent(e, out)?;
                }
            }
            Kind::Str {
                carrier: StrCarrier::Gc(Encoding::Wtf16),
                nullable: false,
            } => out.push("\"\""),
            _ => out.extend(self.f.jsw(r)?.iter().map(|j| j.zero())),
        }
        Ok(())
    }

    fn tuple_lower(
        &mut self,
        b: &mut Body,
        elems: &[Repr],
        fields: Option<&[String]>,
        v: &str,
        what: &str,
        m: Mode,
    ) -> Result<Vec<String>> {
        if m.checked {
            b.line(tuple_check(v, elems.len(), fields, what));
        }
        let mut out = Vec::new();
        for (i, e) in elems.iter().enumerate() {
            let x = b.bind(elem_of(v, fields, i));
            out.extend(self.lower(b, e, &x, m)?);
        }
        Ok(out)
    }

    fn array_lower(&mut self, elem: &Repr, s: Space, m: Mode) -> Result<String> {
        let key = format!("alower {} {s:?} {:?}", m.key(), elem);
        let e = self.f.elem(elem, s)?;
        let elem = elem.clone();
        self.helper(key, move |g, name| {
            let mut b = Body::default();
            // A trusted value with no length is empty: it can't size an
            // allocation.
            if m.checked {
                b.line(format!("$array(v, {});", js_str(&format!("{}[]", elem.ty))));
                b.line("const n = v.length;");
            } else {
                b.line("const n = v.length >>> 0;");
            }
            if s == Space::Lang
                && !g.f.wide
                && matches!(
                    elem.kind,
                    Kind::Str {
                        carrier: StrCarrier::Linear(Encoding::Utf8),
                        nullable: false
                    }
                )
            {
                g.allocn = true;
                let check = if m.checked { "$str" } else { "$ustr" };
                b.line("const p = n ? $L.alloc(n * 8, 4, cx) : 4;");
                b.line(format!("if (n) $lowerStrs(v, n, p, cx, {check});"));
                b.line("return [p, n];");
                return Ok(b.finish(&format!("function {name}(v, cx)")));
            }
            let mut out = Vec::new();
            if e.size > 0 {
                b.line(format!(
                    "const p = n ? {}.alloc(n * {}, {}, cx) : {};",
                    s.js(),
                    e.size,
                    e.align,
                    e.align
                ));
                out.push(g.wire_ptr(s, "p"));
            }
            if e.refs > 0 {
                g.talloc |= s == Space::Lang;
                g.lang_slots |= s == Space::Lang;
                b.line(format!(
                    "const x0 = n ? {}.talloc(n * {}, cx) : 0;",
                    s.js(),
                    e.refs
                ));
                out.push("x0".into());
            }
            out.push(g.wire_ptr(s, "n"));
            b.open("for (let i = 0; i < n; i++) {");
            b.line("const e = v[i];");
            let conv = !e.convs.is_empty();
            if conv {
                b.line("const m = $S.mark();");
                b.open("try {");
            }
            let w = g.lower(&mut b, &elem, "e", m)?;
            if e.size > 0 {
                b.line(format!("const dv = {}.dv();", s.js()));
                b.line(format!("const o = p + i * {};", e.size));
            }
            if e.refs > 0 {
                b.line(format!("const x = x0 + i * {};", e.refs));
            }
            g.store_elem(&mut b, s, &e, &w);
            if conv {
                b.close("} finally {");
                b.depth += 1;
                b.line("$S.reset(m);");
                b.close("}");
            }
            b.close("}");
            b.line(format!("return [{}];", out.join(", ")));
            Ok(b.finish(&format!("function {name}(v, cx)")))
        })
    }

    /// The nested enum an arm holds, when its leaves join the containing
    /// enum's discrimination (§8).
    fn nested(a: &ArmLayout) -> Option<&Rc<EnumLayout>> {
        if !a.js.is_empty() || a.fallback {
            return None;
        }
        match a.payload.as_slice() {
            [Repr {
                kind:
                    Kind::Enum {
                        layout,
                        nullable: false,
                    },
                ..
            }] if layout.origin != Origin::Nested && !matches!(layout.shape, Shape::Carrier(_)) => {
                Some(layout)
            }
            _ => None,
        }
    }

    /// The arms `e` tests, in order (§8): as declared, own arms then base
    /// arms and the `@fallback` last, with each nested enum's arms in place
    /// of the arm holding it. An enum already being expanded stays one arm.
    fn leaves(e: &EnumLayout, stack: &mut Vec<String>) -> Vec<Leaf> {
        stack.push(e.id());
        let mut out = Vec::new();
        for &i in &e.tests {
            match Self::nested(&e.arms[i]) {
                Some(n) if !stack.contains(&n.id()) => {
                    for mut l in Self::leaves(n, stack) {
                        l.route.insert(0, i);
                        out.push(l);
                    }
                }
                _ => out.push(Leaf { route: vec![i] }),
            }
        }
        stack.pop();
        out
    }

    /// An enum's zero wire values, and each arm's slots, in its helpers'
    /// `[arm, slots...]` form.
    fn enum_parts(&self, e: &EnumLayout) -> Result<(Vec<&'static str>, Vec<Vec<usize>>)> {
        let gc = self.f.enum_has_gc(e);
        let zeros: Vec<&'static str> = match &e.shape {
            Shape::Payload { slots } if !gc => slots
                .iter()
                .map(|s| crate::form::Jv::of(s).zero())
                .collect(),
            Shape::Payload { .. } => {
                let mut z = Vec::new();
                for a in &e.arms {
                    for p in &a.payload {
                        z.extend(self.f.jsw(p)?.iter().map(|j| j.zero()));
                    }
                }
                z
            }
            _ => Vec::new(),
        };
        let mut regions = Vec::new();
        let mut at = 0;
        for a in &e.arms {
            regions.push(self.arm_wire(e, a, gc, &mut at)?);
        }
        Ok((zeros, regions))
    }

    /// `e`'s wire for its arm `i`, from the arm's payload values.
    fn arm_wire_values(&self, e: &EnumLayout, i: usize, vals: &[String]) -> Result<Vec<String>> {
        let a = &e.arms[i];
        if !matches!(e.shape, Shape::Payload { .. }) {
            return Ok(vec![a.index.to_string()]);
        }
        let (zeros, regions) = self.enum_parts(e)?;
        let mut out: Vec<String> = zeros.iter().map(|z| z.to_string()).collect();
        for (s, v) in regions[i].iter().zip(vals) {
            out[*s] = v.clone();
        }
        out.insert(0, a.index.to_string());
        Ok(out)
    }

    /// The payload values of the arm `route[0]` of `e`, lowering `v` into
    /// the nested arms the rest of the route names.
    fn route_lower(
        &mut self,
        b: &mut Body,
        e: &EnumLayout,
        route: &[usize],
        v: &str,
        m: Mode,
    ) -> Result<Vec<String>> {
        let a = &e.arms[route[0]];
        if route.len() == 1 {
            return self.arm_lower(b, a, v, m);
        }
        let n = Self::nested(a).expect("a nested arm").clone();
        let inner = self.route_lower(b, &n, &route[1..], v, m)?;
        self.arm_wire_values(&n, route[1], &inner)
    }

    /// A dispatch test for an arm payload (§8, "Arm tests").
    pub(crate) fn test(&mut self, r: &Repr, v: &str) -> Result<String> {
        self.test_as(r, v, true)
    }

    /// Whether `v` is a valid `r`, for a value check rather than an arm
    /// test: a class with no value checks as an interface (§8).
    fn value_test(&mut self, r: &Repr, v: &str) -> Result<String> {
        self.test_as(r, v, false)
    }

    fn test_as(&mut self, r: &Repr, v: &str, arm: bool) -> Result<String> {
        let base = match &r.kind {
            Kind::Scalar(s) | Kind::NullScalar(s, _) => scalar_test(*s, v, arm),
            Kind::Str { .. } => str_test(v),
            // A `unit` value is ignored, not checked (§3).
            Kind::Unit => "true".into(),
            Kind::Vec { bigint: true, .. } => scalar_test(Scalar::I64, v, true),
            Kind::Vec { buffer: true, .. } => {
                format!("({v} instanceof ArrayBuffer || ArrayBuffer.isView({v}))")
            }
            Kind::Vec { elem, .. } => format!("{v} instanceof {}", typed_array(*elem)),
            Kind::Array { .. } => array_test(v),
            // A struct is tested as an interface is (§4).
            Kind::Tuple {
                fields: Some(_), ..
            } => format!("$isObject({v})"),
            Kind::Tuple { elems, .. } => {
                format!("({} && {v}.length === {})", array_test(v), elems.len())
            }
            Kind::Host { of, .. } => match of {
                of if of.symbol() => format!("typeof {v} === \"symbol\""),
                Host::Class { path, lib, .. } if self.type_alts(path, *lib).is_some() => {
                    let alts = self.type_alts(path, *lib).expect("checked");
                    self.instance_test(&alts, v, !arm)?
                }
                Host::Class {
                    path,
                    lib,
                    interface: false,
                    ..
                } if arm => format!("$isInstance({v}, {})", self.class_value(path, *lib)?),
                Host::Class {
                    path,
                    lib,
                    interface: false,
                    ..
                } => format!("$isValue({v}, {})", self.class_value(path, *lib)?),
                Host::Class { .. } => format!("$isObject({v})"),
                Host::Any => "true".into(),
                Host::Box(inner) => self.test_as(inner, v, arm)?,
                Host::Future { .. } => format!("$isThenable({v})"),
            },
            Kind::Enum { layout, .. } => match layout.shape {
                // A carrier enum is an open set, so no arm of its own
                // tests it (§8).
                Shape::Carrier(c) => scalar_test(c, v, arm),
                _ => {
                    let t = self.enum_test(layout)?;
                    format!("{t}({v})")
                }
            },
            Kind::Handle { class, .. } => {
                let reg = self.class_handles()?;
                let c = self.class_var(class)?;
                format!("{reg}.owns({v}, {c})")
            }
            Kind::Fn {
                provided: Some(_), ..
            } => {
                let reg = self.fn_handles(&Self::fn_name(r));
                format!("{reg}.owns({v}, Function)")
            }
            Kind::Fn { .. } => format!("typeof {v} === \"function\""),
            Kind::Erased { .. } => "true".into(),
            _ => return unsupported(format!("an arm test for `{}`", r.ty)),
        };
        let nullable = match &r.kind {
            Kind::NullScalar(..) => true,
            Kind::Str { nullable, .. }
            | Kind::Vec { nullable, .. }
            | Kind::Array { nullable, .. }
            | Kind::Tuple { nullable, .. }
            | Kind::Enum { nullable, .. }
            | Kind::Host { nullable, .. }
            | Kind::Handle { nullable, .. }
            | Kind::Fn { nullable, .. }
            | Kind::Erased { nullable } => *nullable,
            _ => false,
        };
        Ok(if !nullable || base == "true" {
            base
        } else if r.js_null {
            format!("({v} === null || {base})")
        } else {
            format!("({v} == null || {base})")
        })
    }

    /// Whether `v` is the none of a nullable enum. An `E!`'s `undefined`
    /// is the enum's when an arm takes it, and trusted, its absence
    /// otherwise (§10).
    fn enum_none(&mut self, r: &Repr, e: &Rc<EnumLayout>, v: &str, m: Mode) -> Result<String> {
        Ok(if !r.js_null {
            format!("{v} == null")
        } else if m.checked {
            format!("{v} === null")
        } else {
            let t = self.enum_test(e)?;
            format!("({v} === null || {v} === undefined && !{t}({v}))")
        })
    }

    /// Whether `v` is some arm of the enum, for a nested enum's arm test.
    fn enum_test(&mut self, e: &Rc<EnumLayout>) -> Result<String> {
        let key = format!("etest {}", e.id());
        let e = e.clone();
        self.helper(key, move |g, name| {
            let mut b = Body::default();
            for &i in &e.tests {
                let a = &e.arms[i];
                if a.fallback {
                    b.line("return true;");
                    return Ok(b.finish(&format!("function {name}(v)")));
                }
                // A `T?!`'s value arm, which the enum's own lowering takes
                // untested, holds only a `T?` to an enum it's an arm of.
                let t = match a.payload.as_slice() {
                    [p] if e.origin == Origin::Nested => g.test(p, "v")?,
                    _ => g.arm_test(&e, a, "v")?,
                };
                b.line(format!("if ({t}) return true;"));
            }
            b.line("return false;");
            Ok(b.finish(&format!("function {name}(v)")))
        })
    }

    fn arm_test(&mut self, e: &EnumLayout, a: &ArmLayout, v: &str) -> Result<String> {
        if let Some(l) = a.js.literal() {
            return Ok(format!("{v} === {}", literal(l)));
        }
        if let Some(alts) = self.arm_alts(e, a)? {
            return self.instance_test(&alts, v, false);
        }
        if e.origin == Origin::Nested {
            return Ok(if a.payload.is_empty() {
                format!("{v} === null")
            } else {
                "true".into()
            });
        }
        match a.payload.len() {
            0 => Ok("false".into()),
            1 => self.test(&a.payload[0], v),
            n => Ok(format!("(Array.isArray({v}) && {v}.length === {n})")),
        }
    }

    /// An `instance` test (§4): an `instanceof` one of the alternatives'
    /// classes, any object for one that names none, then its property
    /// predicates, `===` a literal or `in` the value. As a `value` check,
    /// a class with no value at runtime takes any object, as its own
    /// check does (§8). As an arm's test it never matches.
    pub(crate) fn instance_test(&mut self, alts: &[Alt], v: &str, value: bool) -> Result<String> {
        let mut out = Vec::new();
        for a in alts {
            let mut t = match &a.head {
                Some(Head::Class(loc, lib)) => {
                    let c = self.located_class(loc, *lib)?;
                    let is = if value { "$isValue" } else { "$isInstance" };
                    format!("{is}({v}, {c})")
                }
                Some(h @ (Head::Global(_) | Head::Interface(_))) => {
                    format!("$isInstance({v}, {})", self.head_value(h)?)
                }
                None => format!("$isObject({v})"),
            };
            for (k, holds) in &a.props {
                let _ = match holds {
                    Holds::Lit(l) => write!(t, " && {} === {}", prop(v, k), lit(l)),
                    Holds::There => write!(t, " && {} in {v}", js_str(k)),
                    Holds::Kind(kind) => {
                        let is = self.kind_test(kind, &prop(v, k), value)?;
                        write!(t, " && {is}")
                    }
                };
            }
            out.push(t);
        }
        Ok(match (alts, out.as_slice()) {
            ([a], [t]) if a.props.is_empty() => t.clone(),
            _ => format!("({})", out.join(" || ")),
        })
    }

    /// Whether `v`, a property an `instance` test reads, is of `kind`
    /// (§4): the test an arm of that kind runs (§8), a class's as the
    /// test's own class is tested.
    fn kind_test(&mut self, kind: &PropKind<Head>, v: &str, value: bool) -> Result<String> {
        Ok(match kind {
            PropKind::Str => str_test(v),
            PropKind::Number => scalar_test(Scalar::F64, v, true),
            PropKind::Bool => scalar_test(Scalar::Bool, v, true),
            PropKind::BigInt => scalar_test(Scalar::I64, v, true),
            PropKind::Array => array_test(v),
            PropKind::Class(Head::Class(loc, lib)) => {
                let c = self.located_class(loc, *lib)?;
                let is = if value { "$isValue" } else { "$isInstance" };
                format!("{is}({v}, {c})")
            }
            PropKind::Class(h @ (Head::Global(_) | Head::Interface(_))) => {
                format!("$isInstance({v}, {})", self.head_value(h)?)
            }
        })
    }

    /// The JS value a path names where it's read: an IR class's, or else
    /// a JS global, such as the built-in `err`'s `TypeError` (§15).
    pub(crate) fn head_value(&mut self, h: &Head) -> Result<String> {
        match h {
            Head::Class(loc, lib) => self.decl_value_in(loc, *lib),
            Head::Global(p) | Head::Interface(p) => {
                let module = match &p.base {
                    Base::Module(spec) | Base::Lib(_, Some(spec)) => Some(spec.as_str()),
                    _ => None,
                };
                self.path_value(module, &p.segments)
            }
        }
    }

    /// The flattened enum behind a layout; `None` for `T?!`, whose arms
    /// have no `@js` entries of their own.
    fn flat_of(&self, e: &EnumLayout) -> Result<Option<enums::Flat<'b>>> {
        let r = match &e.origin {
            Origin::Nested => return Ok(None),
            Origin::Err => enums::EnumRef {
                loc: None,
                lib: None,
                decl: enums::builtin_err(),
            },
            Origin::Decl(loc) => {
                let cx = Context {
                    lib: e.lib,
                    ..Context::default()
                };
                enums::resolve(&self.l.keys.symbols, &loc.absolute(), &cx)
                    .ok_or_else(|| Error::Import(format!("can't resolve the enum `{}`", e.path)))?
            }
        };
        let flat = enums::flatten(&self.l.keys.symbols, r).map_err(|es| {
            Error::Import(
                es.iter()
                    .map(ToString::to_string)
                    .collect::<Vec<_>>()
                    .join("; "),
            )
        })?;
        Ok(Some(flat))
    }

    /// `f` of the context an arm's paths are written in: the enum's that
    /// declares it.
    fn in_arm<R>(
        &self,
        e: &EnumLayout,
        a: &ArmLayout,
        f: impl FnOnce(&Symbols<'_>, &Context<'_>) -> R,
    ) -> Result<R> {
        let flat = self.flat_of(e)?;
        let cx = flat
            .as_ref()
            .and_then(|f| f.arms.iter().find(|x| x.arm.name == a.name))
            .map(|x| x.context())
            .unwrap_or_default();
        Ok(f(&self.l.keys.symbols, &cx))
    }

    /// The alternatives of an arm's own `instance`.
    pub(crate) fn arm_alts(&self, e: &EnumLayout, a: &ArmLayout) -> Result<Option<Vec<Alt>>> {
        let Some(preds) = a.js.instance() else {
            return Ok(None);
        };
        match self.in_arm(e, a, |symbols, cx| instance::alts(symbols, preds, cx))? {
            Some(alts) => Ok(Some(alts)),
            None => Err(Error::Import(format!(
                "the `instance` of arm `{}` of `{}` is written in terms of itself",
                a.name, e.path
            ))),
        }
    }

    /// The class an arm's JS error is made of (§15): its `new`, else the
    /// first its `instance` tests for.
    pub(crate) fn arm_class(&self, e: &EnumLayout, a: &ArmLayout) -> Result<Option<Head>> {
        self.in_arm(e, a, |symbols, cx| {
            match (a.js.new_value(), a.js.instance()) {
                (Some(p), _) => Some(instance::class(symbols, p, cx)),
                (None, Some(preds)) => instance::constructs(symbols, preds, cx),
                (None, None) => None,
            }
        })
    }

    /// The test a class or interface gives itself with `instance` (§4).
    fn type_alts(&self, canonical: &str, lib: Option<usize>) -> Option<Vec<Alt>> {
        let Ok(Type::Named(r)) = text::parse_type(canonical) else {
            return None;
        };
        let cx = Context {
            lib,
            ..Context::default()
        };
        instance::of_type(&self.l.keys.symbols, &r.path, &cx)
    }

    /// The enum and arm a leaf's route ends at.
    fn leaf<'e>(e: &'e EnumLayout, route: &[usize]) -> (&'e EnumLayout, &'e ArmLayout) {
        let (last, nested) = route.split_last().expect("a route");
        let mut x = e;
        for &i in nested {
            x = Self::nested(&x.arms[i]).expect("a nested arm");
        }
        (x, &x.arms[*last])
    }

    /// The body of a helper dispatching `v` to its arm of `e` (§8): the
    /// first arm whose test passes, in order, and the `@fallback` takes
    /// what's left. `arm` writes the conversion of the arm a route ends
    /// at, and gives what the helper returns for it.
    fn enum_dispatch(
        &mut self,
        e: &EnumLayout,
        mut arm: impl FnMut(&mut Self, &mut Body, &[usize]) -> Result<String>,
    ) -> Result<Body> {
        let mut b = Body::default();
        for l in &Self::leaves(e, &mut Vec::new()) {
            let (x, a) = Self::leaf(e, &l.route);
            let test = if a.fallback {
                None
            } else {
                match self.arm_test(x, a, "v")? {
                    t if t == "false" => continue,
                    t => Some(t),
                }
            };
            b.open(match &test {
                Some(t) => format!("if ({t}) {{"),
                None => "{".into(),
            });
            let r = arm(self, &mut b, &l.route)?;
            b.line(format!("return {r};"));
            b.close("}");
            if test.is_none() {
                return Ok(b);
            }
        }
        b.line(format!("$fail({}, v);", js_str(&e.path)));
        Ok(b)
    }

    /// Discriminates `v` into its arm and fills that arm's slots (§8): the
    /// helper returns the index, or `[arm, slots...]` for a payload enum.
    /// A nested enum's arms are tested among the containing enum's.
    fn enum_lower(&mut self, e: &Rc<EnumLayout>, m: Mode) -> Result<String> {
        let key = format!("elower {} {}", m.key(), e.id());
        let e = e.clone();
        self.helper(key, move |g, name| {
            let payload = matches!(e.shape, Shape::Payload { .. });
            let b = g.enum_dispatch(&e, |g, b, route| {
                let vals = g.route_lower(b, &e, route, "v", m)?;
                let w = g.arm_wire_values(&e, route[0], &vals)?;
                Ok(if payload {
                    format!("[{}]", w.join(", "))
                } else {
                    w[0].clone()
                })
            })?;
            Ok(b.finish(&format!("function {name}(v, cx)")))
        })
    }

    fn arm_lower(&mut self, b: &mut Body, a: &ArmLayout, v: &str, m: Mode) -> Result<Vec<String>> {
        match a.payload.len() {
            0 => Ok(Vec::new()),
            1 => self.lower(b, &a.payload[0], v, m),
            n => {
                if m.checked {
                    b.line(format!("$tuple({v}, {n}, {});", js_str(&a.name)));
                }
                let mut out = Vec::new();
                for (i, p) in a.payload.iter().enumerate() {
                    let x = b.bind(format!("{v}[{i}]"));
                    out.extend(self.lower(b, p, &x, m)?);
                }
                Ok(out)
            }
        }
    }

    // Errors (§15).

    pub fn tag_var(&mut self, e: &Rc<EnumLayout>) -> String {
        if let Some((_, v, _)) = self.tags.iter().find(|(p, _, _)| *p == e.path) {
            return v.clone();
        }
        let v = format!("$tag{}", self.tags.len());
        self.tags.push((e.path.clone(), v.clone(), e.clone()));
        v
    }

    /// Maps a caught JS value to `[arm, message]` of a `throws` enum: arms in
    /// discrimination order by class match, the `@fallback` last.
    fn error_map(&mut self, e: &Rc<EnumLayout>) -> Result<String> {
        let key = format!("emap {}", e.id());
        let e = e.clone();
        self.helper(key, move |g, name| {
            let mut b = Body::default();
            for &i in &e.tests {
                let a = &e.arms[i];
                if a.fallback {
                    b.line(format!("return [{}, $message(e)];", a.index));
                    return Ok(b.finish(&format!("function {name}(e)")));
                }
                // A test that throws doesn't match (§15).
                if let Some(alts) = g.arm_alts(&e, a)? {
                    let t = g.instance_test(&alts, "e", false)?;
                    b.line(format!(
                        "if ($test(() => {t})) return [{}, $message(e)];",
                        a.index
                    ));
                }
            }
            Err(Error::Import(format!("`{}` has no `@fallback`", e.path)))
        })
    }

    // Imports.

    /// The glue function for an import, over its glue wire.
    pub fn func(&mut self, name: &str, func: &Func<'_>) -> Result<String> {
        let mut b = Body::default();
        let mut params = Vec::new();
        let mut wires: Vec<Vec<String>> = Vec::new();
        for (i, p) in func.sig.params.iter().enumerate() {
            let n = self.f.jsw(&p.repr)?.len();
            let ws: Vec<String> = (0..n).map(|j| format!("w{i}_{j}")).collect();
            params.extend(ws.iter().cloned());
            wires.push(ws);
        }
        match &func.op {
            Op::InstanceOf(path) => {
                let own = instance::of_type(&self.l.keys.symbols, path, &Context::default());
                let test = match own {
                    Some(alts) => self.instance_test(&alts, "v", false)?,
                    None => format!("$isInstance(v, {})", self.class_check(path, None)?),
                };
                b.line(format!("return {test} ? 1 : 0;"));
                return Ok(b.finish(&format!("function {name}(v)")));
            }
            Op::ArrLen => {
                b.line("return $array(v, \"Arr\").length;");
                return Ok(b.finish(&format!("function {name}(v)")));
            }
            Op::IsNullish => {
                b.line("return v == null ? 1 : 0;");
                return Ok(b.finish(&format!("function {name}(v)")));
            }
            Op::IsUndefined => {
                b.line("return v === undefined ? 1 : 0;");
                return Ok(b.finish(&format!("function {name}(v)")));
            }
            Op::Constant(_) => unreachable!("served by the bridge module"),
            Op::ArrGet(r) => {
                b.line("$array(v, \"Arr\");");
                b.line("const i = w1_0 >>> 0;");
                b.line("if (i >= v.length) throw new TypeError(\"an index out of range\");");
                let m = Mode {
                    checked: self.validation != Validation::Off,
                    unbox: true,
                    trusted: false,
                };
                match &r.kind {
                    Kind::Vec {
                        elem: Scalar::U8,
                        buffer: false,
                        ..
                    } => {
                        b.line("const x = v[i];");
                        b.line(format!("const e = {};", unbox_bytes("x", m.checked)));
                    }
                    _ => b.line("const e = v[i];"),
                }
                let body = |g: &mut Self, b: &mut Body| g.lower(b, r, "e", m);
                self.returning(&mut b, body)?;
                return Ok(b.finish(&format!("function {name}(v, w1_0)")));
            }
            // `tw:box T?` writes none as the box's none, whichever empty
            // the subject has.
            Op::Box(r) => {
                let r = &Repr {
                    js_null: self.null_none(),
                    ..r.clone()
                };
                let v = if self.null_none() && r.kind == Kind::Unit {
                    "null".into()
                } else {
                    self.lift(r, &wires[0])?
                };
                b.line(format!("return {v};"));
            }
            Op::Unbox { repr, checked } => {
                let m = Mode {
                    checked: *checked && self.validation != Validation::Off,
                    unbox: true,
                    trusted: false,
                };
                let v = match &repr.kind {
                    Kind::Vec {
                        elem: Scalar::U8,
                        buffer: false,
                        ..
                    } => {
                        b.line(format!("const e = {};", unbox_bytes("v", m.checked)));
                        "e"
                    }
                    _ => "v",
                };
                let body = |g: &mut Self, b: &mut Body| g.lower(b, repr, v, m);
                self.returning(&mut b, body)?;
                return Ok(b.finish(&format!("function {name}(v)")));
            }
            Op::TryUnbox(r) => {
                let (reg, c) = match &r.kind {
                    Kind::Handle { class, .. } => (self.class_handles()?, self.class_var(class)?),
                    _ => (self.fn_handles(&Self::fn_name(r)), "Function".to_string()),
                };
                let null = self.nullable_unwrap(true, "h", "h".into());
                b.line(format!("const h = {reg}.tryUnwrap(v, {c});"));
                b.line(format!("return {null};"));
                return Ok(b.finish(&format!("function {name}(v)")));
            }
            Op::Member(k) => self.member(&mut b, k, func, &wires)?,
            Op::New(k) => self.construct(&mut b, k, func, &wires)?,
            Op::Destroy(r) => {
                let reg = match &r.kind {
                    Kind::Handle { .. } => self.class_handles()?,
                    _ => self.fn_handles(&Self::fn_name(r)),
                };
                b.line(format!("{reg}.destroy({});", wires[0][0]));
            }
            Op::Suspend => {
                b.line("return $suspend(f);");
                return Ok(b.finish(&format!("function {name}(f)")));
            }
            Op::SuspendList => {
                let fs = self.lift(&func.sig.params[0].repr, &wires[0])?;
                b.line(format!("return $suspendList({fs});"));
            }
            Op::FutureState => {
                b.line("return $isFuture(f).state;");
                return Ok(b.finish(&format!("function {name}(f)")));
            }
            Op::FutureCancel => {
                b.line("$cancelFuture(f);");
                return Ok(b.finish(&format!("function {name}(f)")));
            }
            Op::AddListener => {
                b.line("$addListener(f, w);");
                return Ok(b.finish(&format!("function {name}(f, w)")));
            }
            Op::RemoveListener => {
                b.line("$removeListener(f, w);");
                return Ok(b.finish(&format!("function {name}(f, w)")));
            }
            Op::FutureNew => {
                b.line("return $newFuture();");
                return Ok(b.finish(&format!("function {name}()")));
            }
            Op::RetPop(_) | Op::RetPush(_) => {
                unreachable!("the bridge module serves the spill")
            }
            // Under `throws = status` the exception is the one an import
            // reported, held by the bridge module (§15).
            Op::ErrRead(e) if self.l.profile.throws == Throws::Status => {
                let map = self.error_map(e)?;
                b.line(format!("return {map}($B.kept_exn());"));
                return Ok(b.finish(&format!("function {name}()")));
            }
            Op::ErrRead(e) => {
                let map = self.error_map(e)?;
                b.line(format!("return {map}(v);"));
                return Ok(b.finish(&format!("function {name}(v)")));
            }
            Op::ErrTake | Op::ErrRethrow => unreachable!("served by the bridge module"),
            // The error is made when it's thrown, since making it runs
            // user code (§15).
            Op::ErrSet(e) => {
                let out = self.error_out(e)?;
                b.line(format!("$B.pending_set(() => {out}(arm, m));"));
                return Ok(b.finish(&format!("function {name}(arm, m)")));
            }
            Op::WorkAvailable => {
                self.loops = true;
                b.line("$loops.available(l);");
                return Ok(b.finish(&format!("function {name}(l)")));
            }
            Op::LoopDrop => {
                self.loops = true;
                b.line("$loops.drop(l);");
                return Ok(b.finish(&format!("function {name}(l)")));
            }
            // The value lowers as an import's result does, a failure
            // thrown to `E` (§16). A value that isn't a future is the
            // language's failure, not the value's, so it's checked first.
            Op::Get => {
                b.line(format!("const f = $isFuture({});", wires[0][0]));
                let r = func.sig.results.first().expect("the option");
                let unit = matches!(&r.repr.kind, Kind::Tuple { elems, .. } if elems.is_empty());
                let call = format!("$option(f, {unit})");
                let throws = func.sig.throws.clone();
                let key = throws
                    .as_ref()
                    .map(|e| Self::future_key(&r.repr.ty, &e.path))
                    .unwrap_or_default();
                let m = self.mode(self.type_trust(&key));
                self.complete(&mut b, &call, Some(r), throws, &[], Some(m))?;
            }
            Op::States => {
                let fs = self.lift(&func.sig.params[0].repr, &wires[0])?;
                let call = format!("$states({fs})");
                let m = Some(Mode::OWN);
                self.complete(&mut b, &call, func.sig.results.first(), None, &[], m)?;
            }
            Op::AddListenerList | Op::RemoveListenerList => {
                let fs = self.lift(&func.sig.params[0].repr, &wires[0])?;
                let list = match func.op {
                    Op::AddListenerList => "$addListenerList",
                    _ => "$removeListenerList",
                };
                b.line(format!("{list}({fs}, {});", wires[1][0]));
            }
            Op::FutureError(e) => {
                let map = self.error_map(e)?;
                b.line(format!("return {map}($rejection({}));", wires[0][0]));
            }
            Op::Resolve(r) => {
                let v = match r {
                    Some(r) => self.lift(r, &wires[1])?,
                    None => "undefined".into(),
                };
                b.line(format!("$resolver({}).resolve({v});", wires[0][0]));
            }
            Op::Reject(e) => {
                let out = self.error_out(e)?;
                // Making the error runs user code: what it throws rejects.
                b.line(format!(
                    "$resolver({}).reject($made(() => {out}({})));",
                    wires[0][0],
                    wires[1].join(", ")
                ));
            }
            Op::CallFn => {
                let mut callee = String::new();
                let mut rest = false;
                let mut argv = Vec::new();
                let mut trust = Trust::Untrusted;
                for (p, w) in func.sig.params.iter().zip(&wires) {
                    match (&p.role, &p.repr.kind) {
                        (Pos::Callee, Kind::Fn { sig, .. }) => {
                            callee = w[0].clone();
                            rest = sig.rest;
                            trust = self.type_trust(&Self::fn_name(&p.repr));
                        }
                        (Pos::Callee, _) => callee = w[0].clone(),
                        _ => {
                            let v = self.lift(&p.repr, w)?;
                            argv.push(b.bind(v));
                        }
                    }
                }
                if let (true, Some(last)) = (rest, argv.last_mut()) {
                    last.insert_str(0, "...");
                }
                let call = format!("{callee}({})", argv.join(", "));
                let throws = func.sig.throws.clone();
                let m = self.mode(trust);
                self.complete(
                    &mut b,
                    &call,
                    func.sig.results.first(),
                    throws,
                    &[],
                    Some(m),
                )?;
            }
        }
        Ok(b.finish(&format!("function {name}({})", params.join(", "))))
    }

    /// Lowers a result on a cleanup list released if any part fails.
    fn returning(
        &mut self,
        b: &mut Body,
        body: impl FnOnce(&mut Self, &mut Body) -> Result<Vec<String>>,
    ) -> Result<()> {
        b.line("const cx = $cx;");
        b.line("const cxm = cx.n;");
        b.open("try {");
        let w = body(self, b)?;
        self.ret_line(b, &w);
        b.close("} catch (e) {");
        b.depth += 1;
        b.line("$release(cx, cxm);");
        b.line("throw e;");
        b.close("} finally {");
        b.depth += 1;
        b.line("cx.n = cxm;");
        b.close("}");
        Ok(())
    }

    fn member(
        &mut self,
        b: &mut Body,
        k: &Keyed<'_>,
        func: &Func<'_>,
        wires: &[Vec<String>],
    ) -> Result<()> {
        let m = k.member;
        if !matches!(k.role, Role::Import(_)) {
            return Err(Error::Import(format!("{} is an export", k.key)));
        }
        let js = &m.meta.attrs.js;
        // Lift the receiver and parameters.
        let mut recv = None;
        let mut args: HashMap<&str, String> = HashMap::new();
        let mut writeback = Vec::new();
        for (p, w) in func.sig.params.iter().zip(wires) {
            match p.role {
                Pos::This => recv = Some(w[0].clone()),
                Pos::Param(i) => {
                    let param = &m.params[i];
                    let v = match &p.repr.kind {
                        Kind::View {
                            elem,
                            nullable,
                            lend: Lend::Memory,
                            ..
                        } => {
                            let absent = if p.repr.js_null { "null" } else { "undefined" };
                            self.view(*elem, *nullable, w, param.unshared, absent)
                        }
                        _ => self.lift(&p.repr, w)?,
                    };
                    let v = b.bind(v);
                    if param.once {
                        let f = callback(&p.repr);
                        let reg = self.fn_handles(&Self::fn_name(f));
                        b.line(if f.kind == p.repr.kind && !nullable(f) {
                            format!("{reg}.once({v});")
                        } else {
                            format!("if ({v} != null) {reg}.once({v});")
                        });
                    }
                    let present = format!("{v} !== undefined && {v} !== null");
                    // A `*mut T[]` with no memory to view (§11): a GC
                    // array's copy writes back, and a host one is the
                    // language's own array already.
                    if let Kind::View {
                        mutable: true,
                        lend: Lend::Gc,
                        nullable,
                        ..
                    } = &p.repr.kind
                    {
                        let cond = nullable.then(|| present.clone());
                        writeback.push((Space::Scratch, w.clone(), v.clone(), cond));
                    }
                    // An unshared copy of a shared memory writes back.
                    if let (
                        Kind::View {
                            mutable: true,
                            nullable,
                            lend: Lend::Memory,
                            ..
                        },
                        true,
                    ) = (&p.repr.kind, param.unshared)
                    {
                        let cond = match nullable {
                            true => format!("$L.shared && {present}"),
                            false => "$L.shared".into(),
                        };
                        writeback.push((Space::Lang, w.clone(), v.clone(), Some(cond)));
                    }
                    args.insert(&param.name, v);
                }
                _ => return unsupported(format!("{}: a {:?} position", k.key, p.role)),
            }
        }
        self.nullable = nullable_params(m);
        let cx = k.cx.clone();
        let result = func.sig.results.first();
        let future = result.and_then(|r| match &r.repr.kind {
            Kind::Host {
                of: Host::Future { value, .. },
                ..
            } => Some(value.clone()),
            _ => None,
        });
        // Without `throws`, a synchronous throw rejects the future (§16),
        // until the instance has terminated (§15).
        let fold = future.is_some() && func.sig.throws.is_none();
        if fold {
            b.open("try {");
        }
        self.lets(b, js, &mut args, &cx)?;
        let mut call = match js.object() {
            // An object constructor makes no JS call: it's what its fill is.
            Some(e) => self.expr(b, e, &args, &cx)?,
            None => {
                let argv = self.template(b, &m.args(), &args, &cx)?;
                self.call(b, k, recv.as_deref(), &argv)?
            }
        };
        let cancel = js.cancel();
        if let Some(e) = cancel {
            let Some(value) = &future else {
                return Err(Error::Import(format!(
                    "{}: `cancel` needs a `future` result",
                    k.key
                )));
            };
            // `let` values and `$result` live in the cancel closure, with
            // the future.
            let t = b.fresh();
            b.line(format!("const {t} = {call};"));
            args.insert("$result", t.clone());
            let c = self.expr(b, e, &args, &cx)?;
            let check = never_check(value).unwrap_or("null");
            let f = b.fresh();
            b.line(format!(
                "const {f} = $future({t}, {check}, () => {{ {c}(); }});"
            ));
            call = f;
        }
        let throws = func.sig.throws.clone();
        let ctor = matches!(m.kind, MemberKind::New(_));
        let mut wb = Vec::new();
        for (s, w, v, cond) in &writeback {
            let line = format!(
                "$writeback({}, {}, {}, {v});",
                s.js(),
                self.num(*s, &w[0]),
                self.num(*s, &w[1])
            );
            wb.push(match cond {
                Some(c) => format!("if ({c}) {line}"),
                None => line,
            });
        }
        let m = (!ctor).then(|| self.mode(k.trust));
        self.complete(b, &call, result, throws, &wb, m)?;
        if fold {
            b.close("} catch (e) {");
            b.depth += 1;
            b.line(format!("if ({TERMINATED}) throw e;"));
            b.line("return $rejected(e);");
            b.close("}");
        }
        Ok(())
    }

    /// `("tw:new", ctor)`: `new C(...)` with the constructor's arguments
    /// as JS passes them, naming the arm so dispatch takes that one (§17).
    fn construct(
        &mut self,
        b: &mut Body,
        k: &Keyed<'_>,
        func: &Func<'_>,
        wires: &[Vec<String>],
    ) -> Result<()> {
        let m = k.member;
        let mut args: HashMap<&str, String> = HashMap::new();
        for (p, w) in func.sig.params.iter().zip(wires) {
            let Pos::Param(i) = p.role else {
                return unsupported(format!("{}: a {:?} position", k.key, p.role));
            };
            let v = self.lift(&p.repr, w)?;
            args.insert(&m.params[i].name, b.bind(v));
        }
        let argv = self.template(b, &m.args(), &args, &k.cx)?;
        let Some(Target::Decl(loc, _)) = self
            .l
            .keys
            .symbols
            .resolve(&Path::new([k.class().unwrap().name.as_str()]), &k.cx)
        else {
            return Err(Error::Import(format!(
                "can't resolve the owner of {}",
                k.key
            )));
        };
        let var = self.class_var(&location(loc))?;
        let call = format!(
            "($newArm = {}, new {var}({}))",
            js_str(&k.key),
            argv.join(", ")
        );
        let throws = func.sig.throws.clone();
        self.complete(b, &call, func.sig.results.first(), throws, &[], None)
    }

    /// Makes an outgoing call, lowering its result under `m` (a
    /// constructor's is returned as it is, with none) and mapping what it
    /// throws to the `throws` enum's tag.
    fn complete(
        &mut self,
        b: &mut Body,
        call: &str,
        result: Option<&Position>,
        throws: Option<Rc<EnumLayout>>,
        wb: &[String],
        m: Option<Mode>,
    ) -> Result<()> {
        let ctor = m.is_none();
        let lowering = result.is_some_and(|r| !ctor && lowers_alloc(&r.repr));
        if lowering {
            b.line("const cx = $cx;");
            b.line("const cxm = cx.n;");
        }
        if throws.is_some() || lowering {
            b.open("try {");
        }
        match result {
            None => {
                b.line(format!("{call};"));
                for l in wb {
                    b.line(l);
                }
            }
            // A `never` result that returns breaks its contract (§3).
            Some(r) if r.repr.kind == Kind::Never => {
                b.line(format!("{call};"));
                for l in wb {
                    b.line(l);
                }
                b.line("throw new TypeError(\"a `never` call returned\");");
            }
            Some(_) if ctor => {
                b.line(format!("const r = {call};"));
                for l in wb {
                    b.line(l);
                }
                b.line("return r;");
            }
            Some(r) => {
                b.line(format!("const r = {call};"));
                for l in wb {
                    b.line(l);
                }
                let m = m.expect("a result's mode");
                let w = self.lower(b, &r.repr, "r", m)?;
                self.ret_line(b, &w);
            }
        }
        if throws.is_some() || lowering {
            b.close("} catch (e) {");
            b.depth += 1;
            if lowering {
                b.line("$release(cx, cxm);");
            }
            // Under `throws = js` the language catches the JS exception
            // itself and reads it with `tw:err` (§15).
            match &throws {
                Some(e) if self.l.profile.throws == Throws::Tag => {
                    let map = self.error_map(e)?;
                    let tag = self.tag_var(e);
                    b.line("if (e instanceof WebAssembly.Exception) throw e;");
                    b.line(format!("const t = {map}(e);"));
                    // Once the instance has terminated, nothing is thrown
                    // into it (§15). Mapping runs user code, which may be
                    // what terminated it, so the test follows it.
                    b.line(format!("if ({TERMINATED}) throw e;"));
                    if self.l.profile.refs == Refs::Index {
                        // The message in a slot the language owns (§13).
                        b.line("t[1] = $B.tput(t[1]);");
                    }
                    b.line(format!("throw new WebAssembly.Exception({tag}, t);"));
                }
                _ => b.line("throw e;"),
            }
            if lowering {
                b.close("} finally {");
                b.depth += 1;
                b.line("cx.n = cxm;");
            }
            b.close("}");
        }
        Ok(())
    }

    /// The JS expression of the member call itself.
    fn call(
        &mut self,
        b: &mut Body,
        k: &Keyed<'_>,
        recv: Option<&str>,
        argv: &[String],
    ) -> Result<String> {
        let m = k.member;
        let js = &m.meta.attrs.js;
        let jsname = js
            .rename()
            .map(String::from)
            .or_else(|| m.kind.name().map(String::from));
        let symbol = js.symbol().map(String::from);
        let (getter, setter) = (js.contains(&JsEntry::Getter), js.contains(&JsEntry::Setter));
        // The constructor of a type a separate value constructs, which may
        // have no JS value of its own (§6).
        if let (MemberKind::New(_), Some(value)) = (&m.kind, js.new_value()) {
            let module = match &value.base {
                Base::Lexical => k.cx.module,
                Base::Root | Base::Lib(_, None) => None,
                Base::Module(spec) | Base::Lib(_, Some(spec)) => Some(spec.as_str()),
            };
            let value = self.path_value(module, &value.segments)?;
            return Ok(format!("new {value}({})", argv.join(", ")));
        }
        let owner_loc = |g: &Self| -> Result<Option<(Location, Option<usize>)>> {
            match k.owner {
                Some(o) => {
                    let p = Path::new([o.name()]);
                    let (symbols, cx) = (&g.l.keys.symbols, k.owner_cx());
                    match symbols.resolve(&p, &cx) {
                        Some(Target::Decl(loc, _)) => {
                            Ok(Some((loc.clone(), symbols.lib_of(&p, &cx))))
                        }
                        _ => Err(Error::Import(format!(
                            "can't resolve the owner of {}",
                            k.key
                        ))),
                    }
                }
                None => Ok(None),
            }
        };
        // The receiver: the instance, the class or enum, or the enclosing scope.
        let base = match (recv, owner_loc(self)?) {
            (Some(r), _) => r.to_string(),
            (None, Some((loc, lib))) => self.decl_value_in(&loc, lib)?,
            (None, None) => {
                let ns: Vec<String> = k.cx.namespace.iter().map(|s| s.to_string()).collect();
                if ns.is_empty() {
                    match k.cx.module {
                        None => "globalThis".to_string(),
                        Some(_) => String::new(),
                    }
                } else {
                    let scope = Location {
                        module: k.cx.module.map(Into::into),
                        path: ns,
                    };
                    self.decl_value_in(&scope, k.cx.lib)?
                }
            }
        };
        let access = |base: &str, g: &mut Self| -> Result<String> {
            if let Some(s) = &symbol {
                return Ok(format!("{base}[Symbol.{s}]"));
            }
            let n = jsname.clone().unwrap_or_default();
            if base.is_empty() {
                // A top-level member of a module block.
                return g.path_value(k.cx.module, &[n]);
            }
            Ok(prop(base, &n))
        };
        let list = argv.join(", ");
        Ok(match &m.kind {
            MemberKind::New(_) => format!("new {base}({list})"),
            MemberKind::Method(_) if m.is_call() => format!("{base}({list})"),
            MemberKind::Method(_) if m.indexing().is_some() => match (m.indexing(), argv) {
                (Some(Indexing::Get), [i]) => format!("{base}[{i}]"),
                (Some(Indexing::Set), [i, v]) => format!("({base}[{i}] = {v}, undefined)"),
                (Some(Indexing::Delete), [i]) => format!("(delete {base}[{i}], undefined)"),
                _ => {
                    return Err(Error::Import(format!(
                        "{}: `@js(index)` takes one or two arguments, and `@js(delete)` one",
                        k.key
                    )))
                }
            },
            // A method of a TypeScript accessor that is no field (§6).
            MemberKind::Method(_) if !getter && !setter => {
                format!("{}({list})", access(&base, self)?)
            }
            MemberKind::Get(_) => access(&base, self)?,
            MemberKind::Method(_) if getter => access(&base, self)?,
            MemberKind::Method(_) | MemberKind::Set(_) => {
                let v = argv.first().cloned().unwrap_or_else(|| "undefined".into());
                let target = access(&base, self)?;
                b.line(format!("{target} = {v};"));
                "undefined".to_string()
            }
            MemberKind::Const(..) => unreachable!("a constant has no key, and no call"),
        })
    }

    /// The JS argument list of `@js(args = (...))` (§7), outgoing.
    pub(crate) fn template(
        &mut self,
        b: &mut Body,
        t: &[Expr],
        args: &HashMap<&str, String>,
        cx: &Context<'_>,
    ) -> Result<Vec<String>> {
        t.iter().map(|e| self.expr(b, e, args, cx)).collect()
    }

    /// Binds each `let` of `js` in `args`, in order.
    fn lets<'x>(
        &mut self,
        b: &mut Body,
        js: &'x [JsEntry],
        args: &mut HashMap<&'x str, String>,
        cx: &Context<'_>,
    ) -> Result<()> {
        for j in js {
            if let JsEntry::Let(x, e) = j {
                let v = self.expr(b, e, args, cx)?;
                let t = b.fresh();
                b.line(format!("const {t} = {v};"));
                args.insert(x, t);
            }
        }
        Ok(())
    }

    /// A `@js` expression: a constant, a fill, or a path through
    /// bindings, parameters and IR declarations, with `C.new(...)`
    /// constructing.
    pub(crate) fn expr(
        &mut self,
        b: &mut Body,
        e: &Expr,
        args: &HashMap<&str, String>,
        cx: &Context<'_>,
    ) -> Result<String> {
        let arg = |p: &String| {
            let v = args.get(p.as_str()).cloned();
            v.ok_or_else(|| Error::Import(format!("`{p}` isn't a parameter")))
        };
        let (path, call) = match e {
            Expr::Lit(l) => return Ok(lit(l)),
            Expr::Undefined => return Ok("undefined".into()),
            Expr::Spread(p) => return Ok(format!("...{}", arg(p)?)),
            // Without its `undefined` and `null` elements.
            Expr::Array(elems) => {
                let elems = elems
                    .iter()
                    .map(|x| self.expr(b, x, args, cx))
                    .collect::<Result<Vec<_>>>()?;
                return Ok(format!("[{}].filter((v) => v != null)", elems.join(", ")));
            }
            Expr::Fill { over, fields } => {
                // A copy, so the caller's object is as it was (§7).
                let base = match over {
                    Some(p) => format!("{{ ...{} }}", arg(p)?),
                    None => "{}".into(),
                };
                if fields.is_empty() {
                    return Ok(base);
                }
                let o = b.fresh();
                b.line(format!("const {o} = {base};"));
                // An undefined field is left off, as an absent optional
                // member is: dictionaries enumerate own keys.
                for (f, x) in fields {
                    let v = self.expr(b, x, args, cx)?;
                    match x {
                        Expr::Undefined => {}
                        Expr::Lit(_) | Expr::Array(_) | Expr::Fill { .. } => {
                            b.line(format!("{} = {v};", prop(&o, f)))
                        }
                        _ => {
                            let v = b.bind(v);
                            b.line(format!("if ({v} !== undefined) {} = {v};", prop(&o, f)));
                        }
                    }
                }
                return Ok(o);
            }
            Expr::Ref { path, call } => (path, call),
        };
        let call_args = match call {
            Some(xs) => Some(
                xs.iter()
                    .map(|x| self.expr(b, x, args, cx))
                    .collect::<Result<Vec<_>>>()?,
            ),
            None => None,
        };
        if let Some(v) = args.get(path[0].as_str()) {
            let mut s = v.clone();
            for (i, p) in path[1..].iter().enumerate() {
                s = if i == 0 && self.nullable.contains(&path[0]) {
                    opt_prop(&s, p)
                } else {
                    prop(&s, p)
                };
            }
            if let Some(a) = call_args {
                let _ = write!(s, "({})", a.join(", "));
            }
            return Ok(s);
        }
        // The longest prefix naming a declaration.
        for n in (1..=path.len()).rev() {
            let p = Path::new(path[..n].iter().cloned());
            if let Some((loc, TypeDecl::Class(class))) = self.l.keys.symbols.resolve_decl(&p, cx) {
                let rest = &path[n..];
                // An object constructor is what its fill is, of no JS
                // class, with the call's arguments for its parameters.
                let ctor = |m: &&Member| match &m.kind {
                    MemberKind::New(None) => rest == ["new"],
                    MemberKind::New(Some(n)) => rest == [format!("new:{n}")],
                    _ => false,
                };
                let object = class.members.iter().filter(ctor).find_map(|m| {
                    let a = call_args.as_ref().filter(|a| a.len() == m.params.len())?;
                    Some((m, m.meta.attrs.js.object()?, a))
                });
                if let Some((m, fill, a)) = object {
                    let a = a.iter().map(|x| b.bind(x.clone()));
                    let mut params = m.params.iter().map(|p| p.name.as_str()).zip(a).collect();
                    let ccx = self.l.keys.symbols.inside(&p, cx).unwrap_or_default();
                    let ccx = ccx.with_class(class);
                    let outer = std::mem::replace(&mut self.nullable, nullable_params(m));
                    self.lets(b, &m.meta.attrs.js, &mut params, &ccx)?;
                    let o = self.expr(b, fill, &params, &ccx);
                    self.nullable = outer;
                    return o;
                }
                let lib = self.l.keys.symbols.lib_of(&p, cx);
                let c = self.decl_value_in(&loc, lib)?;
                return Ok(match (rest, call_args) {
                    ([m], Some(a)) if m == "new" => format!("new {c}({})", a.join(", ")),
                    (rest, a) => {
                        let mut s = c;
                        for r in rest {
                            s = prop(&s, r);
                        }
                        if let Some(a) = a {
                            let _ = write!(s, "({})", a.join(", "));
                        }
                        s
                    }
                });
            }
        }
        Err(Error::Import(format!("`{}` names nothing", path.join("."))))
    }
}

impl Glue<'_, '_> {
    /// Returns the wire values `w`, the ones past the direct result through
    /// the return area, written last so nothing can move it before the
    /// bridge reads it.
    fn ret_line(&mut self, b: &mut Body, w: &[String]) {
        let Some(a) = self.ret.as_ref().filter(|_| w.len() > 1) else {
            b.line(ret(w));
            return;
        };
        self.ret_used = true;
        let w: Vec<String> = w.iter().map(|v| b.bind(v.clone())).collect();
        b.line("const ra = $ret();");
        for (j, vt, off) in &a.slots {
            let at = if vt.ends_with("32") { off / 4 } else { off / 8 };
            b.line(format!("ra.{vt}[{at}] = {};", w[*j]));
        }
        b.line(format!("return {};", w[a.direct]));
    }
}

fn ret(w: &[String]) -> String {
    match w.len() {
        0 => "return;".into(),
        1 => format!("return {};", w[0]),
        _ => format!("return [{}];", w.join(", ")),
    }
}

/// The nullable parameters of `m`.
fn nullable_params(m: &Member) -> HashSet<String> {
    let nullable = |p: &&Param| matches!(p.ty, Type::Nullable(..));
    let names = m.params.iter().filter(nullable);
    names.map(|p| p.name.clone()).collect()
}

/// The settle-time rule of a `future<never>`, which only rejects (§3).
fn never_check(value: &Repr) -> Option<&'static str> {
    (value.kind == Kind::Never).then_some("$neverResolves")
}

/// Whether `undefined` may be a value of `r` under its empty: `Any` holds
/// it, `unit` ignores it, and a type parameter or an enum's arm may hold it.
fn holds_undefined(r: &Repr) -> bool {
    match &r.kind {
        Kind::Unit | Kind::Erased { .. } => true,
        Kind::Enum { layout, .. } => !matches!(layout.shape, Shape::Carrier(_)),
        Kind::Host { of: Host::Any, .. } => true,
        Kind::Host {
            of: Host::Box(inner),
            ..
        } => holds_undefined(inner),
        _ => false,
    }
}

/// Whether a JS value of `r` may be `undefined`, which a struct's object
/// leaves out (§4): an absent `T?`, a `unit`, or a value that may hold it.
/// A `T!` counts, as a trusted one keeps the empty it is given.
fn may_be_undefined(r: &Repr) -> bool {
    match &r.kind {
        Kind::Scalar(_) | Kind::Lit(_) => false,
        Kind::Str { nullable, .. }
        | Kind::Vec { nullable, .. }
        | Kind::Array { nullable, .. }
        | Kind::Tuple { nullable, .. }
        | Kind::Handle { nullable, .. }
        | Kind::Fn { nullable, .. }
        | Kind::Host {
            of: Host::Class { .. } | Host::Future { .. },
            nullable,
        } => *nullable,
        Kind::Enum { layout, nullable } => *nullable || !matches!(layout.shape, Shape::Carrier(_)),
        _ => true,
    }
}

/// Whether a JS value of `r` holds an array a crossing copies: an
/// `arr<T>`, a tuple (a struct's object too) or a `T[]`, itself or as an
/// enum arm's payload.
fn holds_array(r: &Repr) -> bool {
    match &r.kind {
        Kind::Array { .. } | Kind::Tuple { .. } => true,
        Kind::Vec { bigint, .. } => !bigint,
        Kind::Enum { layout, .. } => layout.arms.iter().any(|a| {
            !a.fallback
                && a.js.is_empty()
                && (a.payload.len() > 1 || a.payload.iter().any(holds_array))
        }),
        _ => false,
    }
}

/// The function type under a `@once` parameter's empties: a `T?!`'s is its
/// value arm's.
fn callback(r: &Repr) -> &Repr {
    match &r.kind {
        Kind::Enum { layout, .. } if layout.origin == Origin::Nested => layout
            .arms
            .iter()
            .find_map(|a| a.payload.first())
            .map_or(r, callback),
        _ => r,
    }
}

fn nullable(r: &Repr) -> bool {
    matches!(
        r.kind,
        Kind::Fn { nullable: true, .. } | Kind::Rec { nullable: true, .. }
    )
}

/// Whether lowering `r` allocates in the language's space.
pub(crate) fn lowers_alloc(r: &Repr) -> bool {
    match &r.kind {
        Kind::Str { carrier, .. } => matches!(carrier, StrCarrier::Linear(_)),
        Kind::Vec { carrier, .. } => *carrier == Carrier::Linear,
        Kind::Array { carrier, elem, .. } => match carrier {
            Carrier::Linear => true,
            Carrier::Gc => lowers_alloc(elem),
            Carrier::Host => false,
        },
        Kind::Tuple { elems, .. } => elems.iter().any(lowers_alloc),
        Kind::Enum { layout, .. } => layout
            .arms
            .iter()
            .any(|a| a.payload.iter().any(lowers_alloc)),
        _ => false,
    }
}

/// A literal's JS value: a literal type's (§13), an arm's (§8).
fn literal(l: &ts_gen_abi::ir::Literal) -> String {
    match l {
        ts_gen_abi::ir::Literal::Str(s) => js_str(s),
        l => ts_gen_abi::text::print_type(&ts_gen_abi::ir::Type::Lit(l.clone())),
    }
}
