//! The lowered IR as JSON: every declaration, and every member with its key
//! and its layout under one profile.
//!
//! Language generators that aren't written in Rust read this, so the IR
//! text, keys and layouts have one implementation. The format is versioned
//! by [`VERSION`]; fields are only ever added within a version.
//!
//! ```text
//! { "format": "ts-gen-abi/lowered", "version": 1, "profile": {..},
//!   "decls": [..], "members": [..] }
//! ```
//!
//! A module's `"exports"` are its export list's entries (§5): `"name"`
//! and `"alias"` as written, and what the entry names of the block's
//! declarations, by `"path"`: its `"type"` (a class, interface, enum or
//! alias) and its `"namespace"`, each null where it names none. A type
//! export has no member: no member's `"scope"` and JS name are the
//! module's and the entry's.
//!
//! A member whose layout can't be computed under the profile carries
//! `"error"` in place of `"sig"`, and its approximations under `"warnings"`.
//! A member's `"scope"` is its module block and `"namespace"` its enclosing
//! namespaces. `"variant"` is the member's name within its group of
//! same-named siblings (§7 conflict renaming, with type arguments spelled),
//! for a generator whose own overloading conflates signatures the IR keeps
//! apart. A parameter `@js(args)` spreads (`...rest`) has `"spread"`, for a
//! generator with variadic parameters.
//!
//! A function type reaching itself through a recursive alias (§3) has
//! `"kind": "rec"` where it recurs: its layouts, each way, are under
//! `"recs"` by its `"ty"`, with `"name"` for a generator that declares it
//! by name. A function type's `"fn"` is the type as its operations and its
//! `"recs"` entry name it: its `"ty"` without the empties of where it
//! stands. Where the recursion grows (§13: the alias's `"grows"`), what
//! recurs is the alias's erased reading, whatever the arguments written.
//!
//! A type parameter names nothing outside its member, so the protocol
//! operations of a type that names one are its erasure's (§13): a box's
//! `"box"` and `"unbox"`, a future's `"get"` and `"resolve"`, and a
//! function type's `"fn"`, `"trampoline"`, `"call"` and `"op"` name and
//! lay out the type with each type parameter as `Any`. Its `"ty"`,
//! `"params"` and `"result"` are the type as written, for a generator's
//! surface.
//!
//! A function flowing to JS is the language's, and one flowing back is
//! JS's (§18). So where a box's `"inner"`, a future's `"value"` or an enum
//! declaration's `"layout"` holds a function, what `tw:box` or `resolve`
//! takes is beside it, under `"boxed"` or `"resolved"`: the same type
//! with each function the language's, and the `"trampoline"` the bridge
//! calls it through. A recursive function type has both under `"recs"`,
//! and a box that a recursive alias reaches inside its own `"boxed"` has
//! the enclosing one's. Where what the operation takes has no layout,
//! `"boxed"` or `"resolved"` holds its `"error"`.
//!
//! A view (`*T[]`, `*mut T[]`, `*buffer`) is `"kind": "view"` under every
//! profile, with `"elem"`, `"mutable"` and `"lend"`: `memory` is
//! `(ptr, len)` into the linear memory, and `gc` or `host` the `vec`
//! carrier's `T[]` where there's no memory (§11).
//!
//! A host class reference and an enum's layout say which IR declares what
//! their `"path"` names, under `"lib"`: a lib by its name, and the IR
//! itself as `null`. An IR and a lib can each declare a type at one path
//! (§5), so a path alone doesn't name one of the two.
//!
//! A host class reference with type arguments carries them under `"args"`,
//! and a class its bases' under `"extendsArgs"` (one list per base), for a
//! generator that keeps them in its surface. Each is what the argument
//! names, without a layout: `"of"` is `param` (a type parameter, by
//! `"name"`), `class` or `interface` (by `"path"` and `"lib"`, with its
//! own `"args"`),
//! `box` (of the `"inner"` scalar, `str` or `bigint`), `array` or `tuple`
//! (a JS array, of the element or elements in `"args"`), `any` or `other`,
//! with `"nullable"`.
//!
//! An exported class, an enum and a function type the language provides
//! carry `"box"` and `"unbox"`: the `tw:box` and `tw:unbox` imports of the
//! type and their core types, for a generator's box helpers (§13).
//!
//! A union (§8) is the enum of its arms where it's used: `"kind": "enum"`,
//! whose `"enum"` has `"origin": "union"`, the union's spelling as its
//! `"path"`, and a `"name"` made of its arms' names. It has no declaration
//! to carry its `"box"` and `"unbox"`, so they're beside its `"enum"`, as
//! are its `"boxed"` and, where its `"enum"` isn't as JS gives it, its
//! `"layout"`.
//!
//! Under `throws = status` (§15) an import that reports a status leads its
//! core results with it. A member's import `"sig"`, a `"box"`/`"unbox"`,
//! and the `tw` operations a type names (a box's `"box"`/`"unbox"`, a
//! future's `"get"` and the rest, a function type's `"call"`) carry
//! `"status"`, whether it does. The top-level `"status"` (null under other
//! profiles) has the codes (`"ok"`, `"error"`, `"exception"`), the
//! `"take"` and `"rethrow"` imports (`("tw:err", "get:")` and
//! `("tw:err", "set:")`), and which operations report one: every one of
//! the `"groups"`, those of a `"prefixed"` group whose name starts with
//! its `"prefix"`, and every member's import.
//!
//! Every protocol name is the profile's (§12, §19), the one the bridge
//! takes: under `rename.tw:box = my:box` an import of the group has
//! `"module": "my:box"`, and under `rename.tw:call:fn(u8) = cb_u8` the
//! function type's `"trampoline"` is `cb_u8`. That holds for a member's
//! `"module"` (the globals' `tw:js/global`), every `{"module", "name"}`
//! and the status `"groups"`. Two names the JSON gives only the parts of
//! are a generator's to rename, from `"profile"`: `("tw:new", key)` of a
//! `"construct"`, and `tw:drop:` of a function type's `"fn"` or an
//! exported class's `"path"`.

use std::cell::RefCell;
use std::collections::HashSet;
use std::fmt::Write;

use crate::ir::*;
use crate::key::{self, Keyed, Role};
use crate::layout::*;
use crate::naming::{self, Slot};
use crate::profile::{Carrier, Encoding, Profile, StrCarrier, Throws};
use crate::protocol;
use crate::resolve::{Context, Location, Symbols, Target, TypeDecl};
use crate::text::name;

pub const FORMAT: &str = "ts-gen-abi/lowered";
pub const VERSION: i64 = 1;

/// A JSON value. Objects keep insertion order, so output is stable.
#[derive(Clone, Debug, PartialEq)]
pub enum Json {
    Null,
    Bool(bool),
    Int(i64),
    Str(String),
    Arr(Vec<Json>),
    Obj(Vec<(String, Json)>),
}

impl Json {
    fn obj() -> Obj {
        Obj(Vec::new())
    }

    fn str(s: impl Into<String>) -> Json {
        Json::Str(s.into())
    }

    fn opt_str(s: Option<impl Into<String>>) -> Json {
        s.map_or(Json::Null, Json::str)
    }

    fn is_scalar(&self) -> bool {
        !matches!(self, Json::Arr(_) | Json::Obj(_))
    }

    /// Two-space indented, with arrays of scalars on one line.
    pub fn pretty(&self) -> String {
        let mut s = String::new();
        self.write(&mut s, 0);
        s.push('\n');
        s
    }

    fn write(&self, out: &mut String, depth: usize) {
        let pad = |out: &mut String, d: usize| out.extend(std::iter::repeat_n("  ", d));
        match self {
            Json::Null => out.push_str("null"),
            Json::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
            Json::Int(n) => {
                let _ = write!(out, "{n}");
            }
            Json::Str(s) => escape(out, s),
            Json::Arr(xs) if xs.is_empty() => out.push_str("[]"),
            Json::Arr(xs) if xs.iter().all(Json::is_scalar) => {
                out.push('[');
                for (i, x) in xs.iter().enumerate() {
                    if i > 0 {
                        out.push_str(", ");
                    }
                    x.write(out, depth);
                }
                out.push(']');
            }
            Json::Arr(xs) => {
                out.push_str("[\n");
                for (i, x) in xs.iter().enumerate() {
                    pad(out, depth + 1);
                    x.write(out, depth + 1);
                    out.push_str(if i + 1 < xs.len() { ",\n" } else { "\n" });
                }
                pad(out, depth);
                out.push(']');
            }
            Json::Obj(fs) if fs.is_empty() => out.push_str("{}"),
            Json::Obj(fs) => {
                out.push_str("{\n");
                for (i, (k, v)) in fs.iter().enumerate() {
                    pad(out, depth + 1);
                    escape(out, k);
                    out.push_str(": ");
                    v.write(out, depth + 1);
                    out.push_str(if i + 1 < fs.len() { ",\n" } else { "\n" });
                }
                pad(out, depth);
                out.push('}');
            }
        }
    }
}

fn escape(out: &mut String, s: &str) {
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => {
                let _ = write!(out, "\\u{:04x}", c as u32);
            }
            c => out.push(c),
        }
    }
    out.push('"');
}

struct Obj(Vec<(String, Json)>);

impl Obj {
    fn set(mut self, k: &str, v: Json) -> Obj {
        self.0.push((k.into(), v));
        self
    }

    fn done(self) -> Json {
        Json::Obj(self.0)
    }

    /// `k` only when `v` isn't `null`.
    fn some(self, k: &str, v: Json) -> Obj {
        match v {
            Json::Null => self,
            v => self.set(k, v),
        }
    }
}

fn carrier(c: Carrier) -> &'static str {
    match c {
        Carrier::Linear => "linear",
        Carrier::Gc => "gc",
        Carrier::Host => "host",
    }
}

fn str_carrier(c: StrCarrier) -> String {
    let enc = |e: Encoding| match e {
        Encoding::Utf8 => "utf8",
        Encoding::Wtf16 => "wtf16",
    };
    match c {
        StrCarrier::Linear(e) => format!("linear+{}", enc(e)),
        StrCarrier::Gc(e) => format!("gc+{}", enc(e)),
        StrCarrier::Host => "host".into(),
    }
}

/// Wire values as the language declares them: under `refs = index` a
/// reference is an `i32` slot (§13).
fn wire(l: &Layouts<'_>, w: &[ValType]) -> Json {
    Json::Arr(
        w.iter()
            .map(|v| Json::str(l.lang_val(v).to_string()))
            .collect(),
    )
}

/// An import as the language declares it: its group is the profile's name
/// for it (§12).
fn import(p: &Profile, i: protocol::Import) -> Json {
    Json::obj()
        .set("module", Json::str(p.name(&i.module)))
        .set("name", Json::str(i.name))
        .done()
}

/// An operation's import, with whether it reports a status under
/// `throws = status` (§15), which is its default group's to say.
fn op(l: &Layouts<'_>, i: protocol::Import) -> Json {
    if l.profile.throws != Throws::Status {
        return import(l.profile, i);
    }
    let status = protocol::reports_status(&i.module, &i.name);
    match import(l.profile, i) {
        Json::Obj(mut fs) => {
            fs.push(("status".into(), Json::Bool(status)));
            Json::Obj(fs)
        }
        j => j,
    }
}

/// `("tw:box", T)` and `("tw:unbox", T)` of a non-null `T`, for a generator's
/// box helpers (§13): the import and its core type, since `T`'s own layout
/// gives the conversions. `null` where `T` has no layout.
fn boxing(
    l: &Layouts<'_>,
    ty: &str,
    box_: crate::layout::Result<Signature>,
    unbox: crate::layout::Result<Signature>,
) -> (Json, Json) {
    let op = |i: protocol::Import, s: crate::layout::Result<Signature>, status: bool| {
        s.and_then(|s| {
            let core = s.core();
            l.lang_core(&if status { l.status(&core) } else { core })
        })
        .map(|c| {
            Json::obj()
                .set("import", import(l.profile, i))
                .set(
                    "status",
                    Json::Bool(status && l.profile.throws == Throws::Status),
                )
                .set("params", wire(l, &c.ty.params))
                .set("results", wire(l, &c.ty.results))
                .set("spill", wire(l, &c.spill))
                .done()
        })
        .unwrap_or(Json::Null)
    };
    (
        op(protocol::box_(ty), box_, false),
        op(protocol::unbox(ty), unbox, true),
    )
}

/// An enum's layout as the language passes it to JS, where a function it
/// holds makes that another than JS gives (§18).
fn boxed(
    l: &Layouts<'_>,
    from_js: &crate::layout::Result<std::rc::Rc<EnumLayout>>,
    to_js: crate::layout::Result<std::rc::Rc<EnumLayout>>,
) -> Json {
    match (from_js, to_js) {
        (Ok(from_js), Ok(to_js)) if *from_js != to_js => enum_layout(l, &to_js),
        (Ok(_), Err(e)) => Json::obj().set("error", Json::str(e.to_string())).done(),
        _ => Json::Null,
    }
}

/// Whether a value of `r` holds a function outside a box, which is the
/// language's flowing to JS and JS's flowing back (§18). A recursive
/// one's layouts are under `recs`, each way.
fn holds_fn(r: &Repr) -> bool {
    match &r.kind {
        Kind::Fn { .. } => true,
        Kind::Array { elem, .. } => holds_fn(elem),
        Kind::Tuple { elems, .. } => elems.iter().any(holds_fn),
        Kind::Enum { layout, .. } => layout.arms.iter().flat_map(|a| &a.payload).any(holds_fn),
        Kind::Host {
            of: Host::Future { value, .. },
            ..
        } => holds_fn(value),
        _ => false,
    }
}

/// What `op`, the box or the resolve of `r`'s type, takes, where that
/// isn't `r`: a function the language gives is its own, with its
/// trampoline. The operation is laid out from its name, as the bridge
/// reads the import.
fn given(
    l: &Layouts<'_>,
    r: &Repr,
    op: impl Fn(&Type, &Context<'_>) -> crate::layout::Result<Signature>,
) -> Json {
    let name = r.name();
    // A recursive alias reaches a box of the same type inside its own.
    if !holds_fn(r) || GIVEN.with(|g| g.borrow().iter().any(|n| n == name)) {
        return Json::Null;
    }
    // An operation with no layout is an `"error"`, as a member's is: a
    // generator would otherwise give the function as it's held.
    let fails = |e: String| Json::obj().set("error", Json::str(e)).done();
    let t = match crate::text::parse_type(name) {
        Ok(t) => t,
        Err(e) => return fails(format!("`{name}` isn't a type: {e}")),
    };
    let sig = match op(&t, &Context::default()) {
        Ok(sig) => sig,
        Err(e) => return fails(e.to_string()),
    };
    match sig.params.into_iter().find(|p| p.role == Pos::Param(0)) {
        Some(p) if p.repr != *r => {
            GIVEN.with(|g| g.borrow_mut().push(name.into()));
            let given = repr(l, &p.repr);
            GIVEN.with(|g| g.borrow_mut().pop());
            given
        }
        _ => Json::Null,
    }
}

fn doc(m: &Meta) -> Json {
    Json::opt_str(m.doc.clone())
}

fn js_name(m: &Meta) -> Json {
    Json::opt_str(m.attrs.js.iter().find_map(|e| match e {
        JsEntry::Name(n) => Some(n.clone()),
        _ => None,
    }))
}

/// The lowered form of `ir` under `profile`.
pub fn lower(ir: &Ir, profile: &Profile) -> Json {
    lower_with(ir, &[], profile)
}

/// The lowered form of `ir` under `profile`, with paths resolved against
/// `libs`, the IRs its `with` names, in order (§5). Each lib's declarations
/// are listed under `libs`, without members: the lib's own bindings provide
/// them.
pub fn lower_with(ir: &Ir, libs: &[&Ir], profile: &Profile) -> Json {
    let l = Layouts::with_libs(ir, libs, profile);
    let mut decls = Vec::new();
    walk_decls(&l, &ir.items, &Context::default(), false, &mut decls);
    let lib_decls = libs
        .iter()
        .map(|lib| {
            let rest: Vec<&Ir> = libs
                .iter()
                .copied()
                .filter(|o| !std::ptr::eq(*o, *lib))
                .collect();
            let ll = Layouts::with_libs(lib, &rest, profile);
            let mut ds = Vec::new();
            walk_decls(&ll, &lib.items, &Context::default(), false, &mut ds);
            Json::obj()
                .set("name", Json::opt_str(lib.lib.clone()))
                .set("decls", Json::Arr(ds))
                .done()
        })
        .collect();
    let keyed = l.keys.members();
    let variants = variants(&keyed, &l.keys.symbols);
    let members = keyed
        .iter()
        .zip(variants)
        .map(|(k, v)| member(&l, k, v))
        .collect();
    let mut recs = Vec::new();
    let mut seen = HashSet::new();
    while let Some((ty, t)) = RECS.with(|r| r.borrow_mut().pop()) {
        if !seen.insert(ty.clone()) {
            continue;
        }
        let cx = Context::default();
        let flows = [("toJs", Flow::ToJs), ("toLang", Flow::ToLang)].map(|(k, f)| {
            let r = l.repr(&t, &cx, f).map(|r| repr(&l, &r));
            (
                k,
                r.unwrap_or_else(|e| Json::obj().set("error", Json::str(e.to_string())).done()),
            )
        });
        let name = match &t {
            Type::Named(r) => {
                r.path.segments.last().cloned().unwrap_or_default()
                    + &r.args.iter().map(spelled_word).collect::<String>()
            }
            _ => String::new(),
        };
        let [(a, ja), (b, jb)] = flows;
        recs.push(
            Json::obj()
                .set("ty", Json::str(ty))
                .set("name", Json::str(name))
                .set(a, ja)
                .set(b, jb)
                .done(),
        );
    }
    let mut p = Json::obj();
    for line in profile.to_string().lines() {
        if let Some((k, v)) = line.split_once(" = ") {
            p = p.set(k, Json::str(v));
        }
    }
    Json::obj()
        .set("format", Json::str(FORMAT))
        .set("version", Json::Int(VERSION))
        .set("profile", p.done())
        .set("status", status_ops(profile))
        .set("lib", Json::opt_str(ir.lib.clone()))
        .set("with", Json::Arr(ir.with.iter().map(Json::str).collect()))
        .set("libs", Json::Arr(lib_decls))
        .set("decls", Json::Arr(decls))
        .set("members", Json::Arr(members))
        .set("recs", Json::Arr(recs))
        .done()
}

thread_local! {
    /// The back-edges [`repr`] met, to lay out under `"recs"`.
    static RECS: RefCell<Vec<(String, Type)>> = const { RefCell::new(Vec::new()) };
    /// The types whose `"boxed"` or `"resolved"` is being written.
    static GIVEN: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
}

fn walk_decls<'a>(
    l: &Layouts<'a>,
    items: &'a [Decl],
    cx: &Context<'a>,
    exported: bool,
    out: &mut Vec<Json>,
) {
    let loc = |n: &str| Location {
        module: cx.module.map(Into::into),
        path: cx
            .namespace
            .iter()
            .map(|s| s.to_string())
            .chain([n.to_string()])
            .collect(),
    };
    for d in items {
        match d {
            Decl::Namespace(n) => {
                out.push(
                    Json::obj()
                        .set("kind", Json::str("namespace"))
                        .set("path", Json::str(key::location(&loc(&n.name))))
                        .set("module", Json::opt_str(cx.module))
                        .set("name", Json::str(&n.name))
                        .set("jsName", js_name(&n.meta))
                        .set("export", Json::Bool(exported || n.export))
                        .set("doc", doc(&n.meta))
                        .done(),
                );
                let mut inner = cx.clone();
                inner.namespace.push(&n.name);
                walk_decls(l, &n.items, &inner, exported || n.export, out);
            }
            Decl::Module(m) => {
                let exports = m.exports.as_ref().map_or(Json::Null, |es| {
                    Json::Arr(
                        es.iter()
                            .map(|e| {
                                let at = |d: &Decl| {
                                    key::location(&Location {
                                        module: Some(m.spec.clone()),
                                        path: d.name().into_iter().map(Into::into).collect(),
                                    })
                                };
                                let named = |ns: bool| {
                                    let kind = |d: &&Decl| match d {
                                        Decl::Namespace(_) => ns,
                                        Decl::Class(_) | Decl::Enum(_) | Decl::Alias(_) => !ns,
                                        Decl::Module(_) | Decl::Member(_) => false,
                                    };
                                    let named = m.items.iter().filter(kind).find(|d| e.names(d));
                                    Json::opt_str(named.map(at))
                                };
                                Json::obj()
                                    .set("name", Json::str(&e.name))
                                    .set("alias", Json::opt_str(e.alias.clone()))
                                    .set("type", named(false))
                                    .set("namespace", named(true))
                                    .done()
                            })
                            .collect(),
                    )
                });
                out.push(
                    Json::obj()
                        .set("kind", Json::str("module"))
                        .set("spec", Json::str(&m.spec))
                        .set("exports", exports)
                        .set("doc", doc(&m.meta))
                        .done(),
                );
                let inner = Context {
                    module: Some(&m.spec),
                    ..Context::default()
                };
                walk_decls(l, &m.items, &inner, false, out);
            }
            Decl::Class(c) => {
                let ccx = cx.with_class(c);
                let tparams = c.tparams.iter().map(|p| tparam(l, p, &ccx)).collect();
                let extends = c
                    .extends
                    .iter()
                    .map(|r| Json::str(l.keys.ty(&Type::Named(r.clone()), &ccx)))
                    .collect();
                let extends_args = match c.extends.iter().any(|r| !r.args.is_empty()) {
                    true => Json::Arr(
                        c.extends
                            .iter()
                            .map(|r| match r.args.is_empty() {
                                true => Json::Arr(Vec::new()),
                                false => type_args(l, &l.type_args(&r.args, &ccx)),
                            })
                            .collect(),
                    ),
                    false => Json::Null,
                };
                let assoc = c
                    .assoc
                    .iter()
                    .map(|a| {
                        let rows = a
                            .rows
                            .iter()
                            .map(|(k, t)| {
                                Json::obj()
                                    .set("arg", Json::str(l.keys.ty(k, &ccx)))
                                    .set("type", Json::str(l.keys.ty(t, &ccx)))
                                    .done()
                            })
                            .collect();
                        Json::obj()
                            .set("name", Json::str(&a.name))
                            .set("param", Json::str(&a.param))
                            .set("rows", Json::Arr(rows))
                            .done()
                    })
                    .collect();
                let kind = match c.kind {
                    ClassKind::Class => "class",
                    ClassKind::Interface => "interface",
                };
                let path = key::location(&loc(&c.name));
                let (box_, unbox) = match (exported || c.export) && c.tparams.is_empty() {
                    true => {
                        let t = Type::named([c.name.as_str()]);
                        boxing(l, &path, l.box_(&t, cx), l.unbox(&t, cx))
                    }
                    false => (Json::Null, Json::Null),
                };
                out.push(
                    Json::obj()
                        .set("kind", Json::str(kind))
                        .set("path", Json::str(key::location(&loc(&c.name))))
                        .set("module", Json::opt_str(cx.module))
                        .set("name", Json::str(&c.name))
                        .set("jsName", js_name(&c.meta))
                        .set("export", Json::Bool(exported || c.export))
                        .set("tparams", Json::Arr(tparams))
                        .set("assoc", Json::Arr(assoc))
                        .set("extends", Json::Arr(extends))
                        .some("extendsArgs", extends_args)
                        .set("doc", doc(&c.meta))
                        .some("box", box_)
                        .some("unbox", unbox)
                        .done(),
                );
            }
            Decl::Enum(e) => {
                let path = Path::new([e.name.as_str()]);
                let t = Type::named([e.name.as_str()]);
                let (box_, unbox) = boxing(
                    l,
                    &key::location(&loc(&e.name)),
                    l.box_(&t, cx),
                    l.unbox(&t, cx),
                );
                let from_js = l.enum_of(&path, cx, Flow::ToLang);
                let boxed = boxed(l, &from_js, l.enum_of(&path, cx, Flow::ToJs));
                let layout = match from_js {
                    Ok(layout) => ("layout", enum_layout(l, &layout)),
                    Err(err) => ("error", Json::str(err.to_string())),
                };
                out.push(
                    Json::obj()
                        .set("kind", Json::str("enum"))
                        .set("path", Json::str(key::location(&loc(&e.name))))
                        .set("module", Json::opt_str(cx.module))
                        .set("name", Json::str(&e.name))
                        .set("jsName", js_name(&e.meta))
                        .set("doc", doc(&e.meta))
                        .set(layout.0, layout.1)
                        .some("boxed", boxed)
                        .some("box", box_)
                        .some("unbox", unbox)
                        .done(),
                );
            }
            Decl::Alias(a) => {
                let acx = cx.with_tparams(&a.tparams);
                let at = loc(&a.name);
                let tparams = a.tparams.iter().map(|p| tparam(l, p, &acx)).collect();
                let this = Type::Named(TypeRef {
                    path: Path::new([a.name.as_str()]),
                    args: a
                        .tparams
                        .iter()
                        .map(|p| Type::named([p.name.as_str()]))
                        .collect(),
                });
                out.push(
                    Json::obj()
                        .set("kind", Json::str("alias"))
                        .set("path", Json::str(key::location(&at)))
                        .set("module", Json::opt_str(cx.module))
                        .set("name", Json::str(&a.name))
                        .set("tparams", Json::Arr(tparams))
                        .set("type", Json::str(l.keys.ty(&this, &acx)))
                        .set("recursive", Json::Bool(l.keys.symbols.recursive(&at)))
                        .set("grows", Json::Bool(l.keys.symbols.grows(&at)))
                        .set(
                            "repr",
                            match a.tparams.is_empty() {
                                true => l
                                    .repr(&this, &acx, Flow::ToLang)
                                    .map_or(Json::Null, |r| repr(l, &r)),
                                false => Json::Null,
                            },
                        )
                        .set("doc", doc(&a.meta))
                        .done(),
                );
            }
            Decl::Member(_) => {}
        }
    }
}

fn tparam(l: &Layouts<'_>, p: &TypeParam, cx: &Context<'_>) -> Json {
    let bound = match &p.bound {
        None => Json::Null,
        Some(Bound::Subtype(t)) => Json::obj()
            .set("subtype", Json::str(l.keys.ty(t, cx)))
            .done(),
        Some(Bound::In(ts)) => Json::obj()
            .set(
                "in",
                Json::Arr(ts.iter().map(|t| Json::str(l.keys.ty(t, cx))).collect()),
            )
            .done(),
        Some(Bound::KeyOf(t)) => Json::obj().set("keyof", Json::str(l.keys.ty(t, cx))).done(),
    };
    // The default's layout, for a generator that erases to it; `null` when
    // it has none (it names a type parameter, for one).
    let default = p
        .default
        .as_ref()
        .and_then(|t| l.repr(t, cx, Flow::ToLang).ok())
        .map_or(Json::Null, |r| repr(l, &r));
    Json::obj()
        .set("name", Json::str(&p.name))
        .set("bound", bound)
        .set("default", default)
        .done()
}

/// Each member's [`naming::variant_names`] name among the members sharing
/// its owner, namespace, staticness, kind and name.
fn variants(keyed: &[Keyed<'_>], symbols: &Symbols<'_>) -> Vec<Option<String>> {
    let mut groups: Vec<(GroupKey<'_>, Vec<usize>)> = Vec::new();
    for (i, k) in keyed.iter().enumerate() {
        let g = group_key(k);
        match groups.iter_mut().find(|(o, _)| *o == g) {
            Some((_, ix)) => ix.push(i),
            None => groups.push((g, vec![i])),
        }
    }
    let mut out = vec![None; keyed.len()];
    for ((.., base), ix) in &groups {
        let Some(base) = base else { continue };
        let slots: Vec<Vec<Slot<'_>>> = ix
            .iter()
            .map(|&i| {
                keyed[i]
                    .member
                    .params
                    .iter()
                    .map(|p| Slot::Param {
                        name: &p.name,
                        ty: &p.ty,
                        rest: false,
                        // A setter's `value` names nothing.
                        dictionary: !matches!(keyed[i].member.kind, MemberKind::Set(_))
                            && naming::is_dictionary(symbols, &p.ty, &keyed[i].cx),
                    })
                    .collect()
            })
            .collect();
        let names = naming::variant_names_with(base, &slots, &spelled_word);
        for (&i, n) in ix.iter().zip(names) {
            out[i] = Some(n);
        }
    }
    out
}

type GroupKey<'a> = (
    Option<&'a str>,
    Option<&'a str>,
    Vec<&'a str>,
    bool,
    &'static str,
    Option<&'a str>,
);

fn group_key<'a>(k: &Keyed<'a>) -> GroupKey<'a> {
    let m = k.member;
    let (kind, n) = match &m.kind {
        MemberKind::Method(n) => ("method", Some(n.as_str())),
        MemberKind::Get(n) => ("get", Some(n.as_str())),
        MemberKind::Set(n) => ("set", Some(n.as_str())),
        MemberKind::New(n) => ("new", n.as_deref().or(Some("new"))),
    };
    (
        k.owner.map(|c| c.name.as_str()),
        k.cx.module,
        k.cx.namespace.to_vec(),
        m.is_static,
        kind,
        n,
    )
}

/// [`naming::type_word`] with type arguments spelled, so `Iterable<F64>`
/// and `Iterable<T>` name apart.
fn spelled_word(t: &Type) -> String {
    match t {
        Type::Named(r) if !r.args.is_empty() => {
            naming::type_word(t) + &r.args.iter().map(spelled_word).collect::<String>()
        }
        Type::Nullable(t, _) => spelled_word(t),
        Type::Array(t) | Type::ArrBox(t) => spelled_word(t) + "Array",
        _ => naming::type_word(t),
    }
}

fn member(l: &Layouts<'_>, k: &Keyed<'_>, variant: Option<String>) -> Json {
    l.take_warnings();
    let m = k.member;
    let (role, module) = match &k.role {
        Role::Import(module) => ("import", Json::str(l.profile.module(module))),
        Role::Export => ("export", Json::Null),
    };
    let owner =
        k.owner.and_then(
            |c| match l.keys.symbols.resolve(&Path::new([c.name.as_str()]), &k.cx) {
                Some(Target::Decl(loc, _)) => Some(key::location(loc)),
                _ => None,
            },
        );
    let (kind, mname) = match &m.kind {
        MemberKind::Method(n) => ("method", Some(n.clone())),
        MemberKind::Get(n) => ("get", Some(n.clone())),
        MemberKind::Set(n) => ("set", Some(n.clone())),
        MemberKind::New(n) => ("new", n.clone()),
    };
    // The signature is the erased reading, where a key is a string (§13).
    let tparams = m
        .tparams
        .iter()
        .filter(|p| !matches!(p.bound, Some(Bound::KeyOf(_))))
        .map(|p| tparam(l, p, &k.cx))
        .collect();
    // `...p` in `@js(args)`: the array's elements are the call's arguments.
    let spread = |p: String| {
        m.meta.attrs.js.args().is_some_and(|args| {
            args.iter()
                .any(|t| matches!(t, Expr::Spread(n) if name(n) == p))
        })
    };
    let params = m
        .params
        .iter()
        .map(|p| {
            let t = match &p.ty {
                Type::Nullable(t, _) => t,
                _ => &p.ty,
            };
            let alias = match t {
                Type::Named(r) => match l.keys.symbols.resolve(&r.path, &k.cx) {
                    Some(Target::Decl(loc, TypeDecl::Alias(_))) => Some(key::location(loc)),
                    _ => None,
                },
                _ => None,
            };
            Json::obj()
                .set("name", Json::str(name(&p.name)))
                .set("alias", Json::opt_str(alias))
                .set("once", Json::Bool(p.once || m.meta.attrs.once))
                .set("unshared", Json::Bool(p.unshared))
                .set("union", Json::Bool(p.union))
                .set("spread", Json::Bool(spread(name(&p.name))))
                .done()
        })
        .collect();
    // The constructor of an exported class with an imported base, as the
    // `tw:new` import (§17).
    let construct = match (&k.role, &m.kind) {
        (Role::Export, MemberKind::New(_)) => l
            .construct(k)
            .and_then(|s| signature(l, &s, true))
            .unwrap_or(Json::Null),
        _ => Json::Null,
    };
    let import = matches!(k.role, Role::Import(_));
    let sig = match l.member(k, &[]).and_then(|s| signature(l, &s, import)) {
        Ok(s) => ("sig", s),
        Err(e) => ("error", Json::str(e.to_string())),
    };
    let o = Json::obj()
        .set("key", Json::str(&k.key))
        .set("role", Json::str(role))
        .set("module", module)
        .set("owner", Json::opt_str(owner))
        .set("scope", Json::opt_str(k.cx.module))
        .set(
            "namespace",
            Json::Arr(k.cx.namespace.iter().map(|n| Json::str(*n)).collect()),
        )
        .set("kind", Json::str(kind))
        .set("name", Json::opt_str(mname))
        .set("variant", Json::opt_str(variant))
        .set("static", Json::Bool(m.is_static))
        .set("jsName", js_name(&m.meta))
        .set("tparams", Json::Arr(tparams))
        .set("params", Json::Arr(params))
        .set("doc", doc(&m.meta))
        .set(sig.0, sig.1)
        .set("construct", construct);
    // The member's approximations, such as a box `T?!` under
    // `box-none = null`.
    let warnings = l.take_warnings();
    if warnings.is_empty() {
        o.done()
    } else {
        o.set(
            "warnings",
            Json::Arr(warnings.iter().map(Json::str).collect()),
        )
        .done()
    }
}

/// `core` is the language's declaration: under `results = single`, slot 0
/// only, with the other result slots in `spill`. An import's leads with its
/// status under `throws = status` (§15).
fn signature(l: &Layouts<'_>, s: &Signature, import: bool) -> crate::layout::Result<Json> {
    let pos = |ps: &[Position]| Json::Arr(ps.iter().map(|p| position(l, p)).collect());
    let core = s.core();
    let core = l.lang_core(&if import { l.status(&core) } else { core })?;
    Ok(Json::obj()
        .set(
            "status",
            Json::Bool(import && l.profile.throws == Throws::Status),
        )
        .set("params", pos(&s.params))
        .set("results", pos(&s.results))
        .set("throws", throws(l, s.throws.as_deref()))
        .set(
            "core",
            Json::obj()
                .set("params", wire(l, &core.ty.params))
                .set("results", wire(l, &core.ty.results))
                .set("spill", wire(l, &core.spill))
                .done(),
        )
        .done())
}

/// Under `throws = status`, the statuses an import reports, and the
/// imports that take and rethrow the exception behind one (§15).
fn status_ops(p: &Profile) -> Json {
    if p.throws != Throws::Status {
        return Json::Null;
    }
    Json::obj()
        .set("ok", Json::Int(protocol::STATUS_OK.into()))
        .set("error", Json::Int(protocol::STATUS_ERROR.into()))
        .set("exception", Json::Int(protocol::STATUS_EXCEPTION.into()))
        .set("take", import(p, protocol::err_take()))
        .set("rethrow", import(p, protocol::err_rethrow()))
        .set(
            "groups",
            Json::Arr(
                protocol::STATUS_GROUPS
                    .iter()
                    .map(|g| Json::str(p.name(g)))
                    .collect(),
            ),
        )
        .set(
            "prefixed",
            Json::Arr(
                protocol::STATUS_PREFIXED
                    .iter()
                    .map(|(g, prefix)| {
                        Json::obj()
                            .set("group", Json::str(p.name(g)))
                            .set("prefix", Json::str(*prefix))
                            .done()
                    })
                    .collect(),
            ),
        )
        .done()
}

/// Under `throws = js` and `throws = status`, `read` and `set` replace the
/// tag (§15).
fn throws(l: &Layouts<'_>, e: Option<&EnumLayout>) -> Json {
    let Some(e) = e else { return Json::Null };
    let o = match l.profile.throws {
        Throws::Tag => Json::obj().set("tag", import(l.profile, protocol::tag(&e.path))),
        Throws::Js | Throws::Status => Json::obj()
            .set("read", import(l.profile, protocol::err_read(&e.path)))
            .set("set", import(l.profile, protocol::err_set(&e.path))),
    };
    o.set("enum", enum_layout(l, e)).done()
}

fn position(l: &Layouts<'_>, p: &Position) -> Json {
    let (role, index) = match &p.role {
        Pos::This => ("this", None),
        Pos::Handle => ("handle", None),
        Pos::Env => ("env", None),
        Pos::Callee => ("callee", None),
        Pos::Future => ("future", None),
        Pos::Index => ("index", None),
        Pos::Param(i) => ("param", Some(*i as i64)),
        Pos::Result => ("result", None),
    };
    let mut o = Json::obj().set("role", Json::str(role));
    if let Some(i) = index {
        o = o.set("index", Json::Int(i));
    }
    // The function value of its own operation: its wire only, since its
    // repr is the one being described.
    if matches!(p.role, Pos::Env | Pos::Callee) {
        return o.set("wire", wire(l, &p.wire)).done();
    }
    o.set("repr", repr(l, &p.repr)).done()
}

/// The name of the lib that declares what a reference names; `null` for
/// the IR's own.
fn lib_name(l: &Layouts<'_>, lib: Option<usize>) -> Json {
    Json::opt_str(
        lib.and_then(|lib| l.keys.symbols.lib_name(lib))
            .map(str::to_string),
    )
}

/// A class reference's type arguments; `null` when it has none.
fn type_args(l: &Layouts<'_>, args: &[TypeArg]) -> Json {
    if args.is_empty() {
        return Json::Null;
    }
    let arg = |a: &TypeArg| {
        let of = |of: &str| Json::obj().set("of", Json::str(of));
        let o = match &a.of {
            ArgOf::Param(name) => of("param").set("name", Json::str(name)),
            ArgOf::Class {
                path,
                lib,
                interface,
                args,
            } => of(if *interface { "interface" } else { "class" })
                .set("path", Json::str(path))
                .set("lib", lib_name(l, *lib))
                .some("args", type_args(l, args)),
            ArgOf::Box(inner) => of("box").set("inner", Json::str(*inner)),
            ArgOf::Array(elem) => {
                of("array").set("args", type_args(l, std::slice::from_ref(&**elem)))
            }
            ArgOf::Tuple(elems) => of("tuple").set("args", type_args(l, elems)),
            ArgOf::Any => of("any"),
            ArgOf::Other => of("other"),
        };
        o.set("nullable", Json::Bool(a.nullable)).done()
    };
    Json::Arr(args.iter().map(arg).collect())
}

/// A type's layout: its canonical spelling, its wire values, and what it is.
pub fn repr(l: &Layouts<'_>, r: &Repr) -> Json {
    let w = l.wire(r).map(|w| wire(l, &w)).unwrap_or(Json::Null);
    let o = Json::obj().set("ty", Json::str(&r.ty)).set("wire", w);
    let nullable = |o: Obj, n: bool| o.set("nullable", Json::Bool(n));
    match &r.kind {
        Kind::Unit => o.set("kind", Json::str("unit")),
        Kind::Lit(l) => o.set("kind", Json::str("literal")).set(
            "value",
            Json::str(crate::text::print_type(&Type::Lit(l.clone()))),
        ),
        Kind::Never => o.set("kind", Json::str("never")),
        Kind::Scalar(s) => o
            .set("kind", Json::str("scalar"))
            .set("scalar", Json::str(s.name())),
        Kind::NullScalar(s, n) => o
            .set("kind", Json::str("scalar"))
            .set("scalar", Json::str(s.name()))
            .set("nullable", Json::Bool(true))
            .set(
                "niche",
                match n {
                    ScalarNull::Niche(v) => Json::Int(*v),
                    ScalarNull::Present => Json::Null,
                },
            ),
        Kind::Str {
            carrier,
            nullable: n,
        } => nullable(
            o.set("kind", Json::str("str"))
                .set("carrier", Json::str(str_carrier(*carrier))),
            *n,
        ),
        Kind::Vec {
            carrier: c,
            nullable: n,
            bigint: true,
            ..
        } => nullable(
            o.set("kind", Json::str("bigint"))
                .set("carrier", Json::str(carrier(*c))),
            *n,
        ),
        Kind::Vec {
            elem,
            carrier: c,
            nullable: n,
            buffer,
            ..
        } => {
            let mut o = o
                .set("kind", Json::str("vec"))
                .set("elem", Json::str(elem.name()))
                .set("carrier", Json::str(carrier(*c)));
            if *buffer {
                o = o.set("buffer", Json::Bool(true));
            }
            nullable(o, *n)
        }
        Kind::Array {
            elem,
            carrier: c,
            nullable: n,
        } => nullable(
            o.set("kind", Json::str("array"))
                .set("elem", repr(l, elem))
                .set("carrier", Json::str(carrier(*c))),
            *n,
        ),
        Kind::Tuple { elems, nullable: n } => nullable(
            o.set("kind", Json::str("tuple")).set(
                "elems",
                Json::Arr(elems.iter().map(|e| repr(l, e)).collect()),
            ),
            *n,
        ),
        Kind::Enum {
            layout,
            nullable: n,
        } => {
            let o = o
                .set("kind", Json::str("enum"))
                .set("enum", enum_layout(l, layout));
            // A union has no declaration to carry its box, nor its layout
            // each way. They're laid out from its name, as the bridge
            // reads the import.
            let o = match (&layout.origin, crate::text::parse_type(&layout.path)) {
                (Origin::Union { params }, Ok(t)) if params.is_empty() && layout.lib.is_none() => {
                    let cx = Context::default();
                    let (box_, unbox) = boxing(l, &layout.path, l.box_(&t, &cx), l.unbox(&t, &cx));
                    // A union names an arm as each use writes it, and spells as
                    // it does where an alias is its own argument: here, as this one.
                    let way = |flow| match l.repr(&t, &cx, flow)?.kind {
                        Kind::Enum {
                            layout: mut way, ..
                        } => {
                            let u = std::rc::Rc::make_mut(&mut way);
                            u.path.clone_from(&layout.path);
                            for (a, named) in u.arms.iter_mut().zip(&layout.arms) {
                                a.name.clone_from(&named.name);
                            }
                            Ok(way)
                        }
                        _ => Err(crate::layout::Error::Invalid(layout.path.clone())),
                    };
                    let from_js = way(Flow::ToLang);
                    let here = match &from_js {
                        Ok(from_js) if from_js != layout => enum_layout(l, from_js),
                        _ => Json::Null,
                    };
                    o.some("layout", here)
                        .some("boxed", boxed(l, &from_js, way(Flow::ToJs)))
                        .some("box", box_)
                        .some("unbox", unbox)
                }
                _ => o,
            };
            nullable(o, *n)
        }
        Kind::Host { of, nullable: n } => {
            let o = o.set("kind", Json::str("host"));
            let o = match of {
                Host::Class {
                    path,
                    lib,
                    interface,
                    args,
                } => o
                    .set(
                        "of",
                        Json::str(if *interface { "interface" } else { "class" }),
                    )
                    .set("path", Json::str(path))
                    .set("lib", lib_name(l, *lib))
                    .some("args", type_args(l, args)),
                Host::Any => o.set("of", Json::str("any")),
                Host::Box(inner) => o
                    .set("of", Json::str("box"))
                    .set("inner", repr(l, inner))
                    .some("boxed", given(l, inner, |t, cx| l.box_(t, cx)))
                    .set("box", op(l, protocol::box_(inner.name())))
                    .set("unbox", op(l, protocol::unbox(inner.name()))),
                Host::Future { value, error } => o
                    .set("of", Json::str("future"))
                    .set("value", repr(l, value))
                    .some("resolved", given(l, value, |t, cx| l.future_resolve(t, cx)))
                    .set("rejection", enum_layout(l, error))
                    .set(
                        "get",
                        op(l, protocol::future_get(value.name(), &error.path)),
                    )
                    .set("errorOp", op(l, protocol::future_error(&error.path)))
                    .set("new", op(l, protocol::future_new()))
                    .set("resolve", op(l, protocol::future_resolve(value.name())))
                    .set("reject", op(l, protocol::future_reject(&error.path))),
            };
            nullable(o, *n)
        }
        Kind::Handle {
            class,
            carrier: c,
            nullable: n,
        } => nullable(
            o.set("kind", Json::str("handle"))
                .set("class", Json::str(class))
                .set("carrier", Json::str(carrier(*c))),
            *n,
        ),
        Kind::Fn {
            sig,
            provided,
            nullable: n,
        } => {
            let params = Json::Arr(sig.params.iter().map(|p| repr(l, p)).collect());
            let ty = r.fn_name();
            let o = o
                .set("kind", Json::str("fn"))
                .set("fn", Json::str(ty))
                .set("params", params)
                .set("result", repr(l, &sig.result))
                .set("throws", throws(l, sig.throws.as_deref()));
            let o = match provided {
                Some(c) => {
                    let some = Repr {
                        ty: ty.into(),
                        erased: None,
                        kind: Kind::Fn {
                            sig: sig.clone(),
                            provided: *provided,
                            nullable: false,
                        },
                        js_null: false,
                    };
                    let (box_, unbox) = boxing(l, ty, l.box_of(some.clone()), l.unbox_of(&some));
                    o.set("provided", Json::str(carrier(*c)))
                        .set(
                            "trampoline",
                            Json::str(l.profile.name(&protocol::call_export(ty))),
                        )
                        .some("box", box_)
                        .some("unbox", unbox)
                }
                None => o
                    .set("provided", Json::Null)
                    .set("call", op(l, protocol::call(ty))),
            };
            let op = l
                .fn_op(r)
                .and_then(|s| signature(l, &s, provided.is_none()))
                .unwrap_or_else(|e| Json::obj().set("error", Json::str(e.to_string())).done());
            nullable(o.set("op", op), *n)
        }
        Kind::Erased { nullable: n } => nullable(o.set("kind", Json::str("erased")), *n),
        Kind::Rec {
            ty,
            provided,
            nullable: n,
            ..
        } => {
            RECS.with(|recs| {
                recs.borrow_mut()
                    .push((r.fn_name().to_string(), (**ty).clone()))
            });
            nullable(
                o.set("kind", Json::str("rec"))
                    .set("fn", Json::str(r.fn_name()))
                    .set(
                        "provided",
                        provided.map_or(Json::Null, |c| Json::str(carrier(c))),
                    ),
                *n,
            )
        }
        Kind::View {
            elem,
            mutable,
            nullable: n,
            lend,
        } => nullable(
            o.set("kind", Json::str("view"))
                .set("elem", Json::str(elem.name()))
                .set("mutable", Json::Bool(*mutable))
                .set(
                    "lend",
                    Json::str(match lend {
                        Lend::Memory => "memory",
                        Lend::Gc => "gc",
                        Lend::Host => "host",
                    }),
                ),
            *n,
        ),
    }
    .done()
}

fn enum_layout(l: &Layouts<'_>, e: &EnumLayout) -> Json {
    let origin = match &e.origin {
        Origin::Decl(_) => "decl",
        Origin::Err => "err",
        Origin::Nested => "nested",
        Origin::Union { .. } => "union",
    };
    let shape = match &e.shape {
        Shape::Index => Json::obj().set("kind", Json::str("index")).done(),
        Shape::Carrier(s) => Json::obj()
            .set("kind", Json::str("carrier"))
            .set("scalar", Json::str(s.name()))
            .done(),
        Shape::Payload { slots } => Json::obj()
            .set("kind", Json::str("payload"))
            .set("slots", wire(l, slots))
            .done(),
    };
    let arms = e
        .arms
        .iter()
        .map(|a| {
            let literal = a.js.literal().map(String::from);
            Json::obj()
                .set("name", Json::str(&a.name))
                .set("index", Json::Int(a.index))
                .set("fallback", Json::Bool(a.fallback))
                .set("literal", Json::opt_str(literal))
                .set(
                    "payload",
                    Json::Arr(a.payload.iter().map(|p| repr(l, p)).collect()),
                )
                .set(
                    "slots",
                    Json::Arr(a.slots.iter().map(|s| Json::Int(*s as i64)).collect()),
                )
                .done()
        })
        .collect();
    let name = match &e.origin {
        Origin::Union { .. } => Json::str(e.union_name()),
        _ => Json::Null,
    };
    Json::obj()
        .set("path", Json::str(&e.path))
        .set("lib", lib_name(l, e.lib))
        .set("origin", Json::str(origin))
        .some("name", name)
        .set("shape", shape)
        .set("arms", Json::Arr(arms))
        .done()
}
