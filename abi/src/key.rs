//! Canonical type spelling, member keys and import modules (IR.md §3, §5,
//! §6, §17).
//!
//! A key is the Wasm import (or export) name of a member: its declaration's
//! full path, `#` or `.`, the member name, then the canonical parameter
//! types. Type paths are printed resolved, so a key never depends on where
//! the member is written.

use std::cell::{Cell, RefCell};
use std::collections::HashSet;
use std::fmt::Write;

use crate::ir::*;
use crate::protocol;
use crate::resolve::{Context, Location, Symbols, Target};
use crate::text;

pub struct Keys<'a> {
    ir: &'a Ir,
    libs: Vec<&'a Ir>,
    pub symbols: Symbols<'a>,
    /// The aliases [`Keys::ty`] is spelling the expansion of.
    expanding: RefCell<Vec<Path>>,
    /// Whether [`Keys::ty`] is spelling a [`Keys::name`].
    naming: Cell<bool>,
}

/// Whether the language imports a member or exports it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Role {
    /// Imported from this module field: a module specifier, or
    /// [`protocol::GLOBAL`].
    Import(String),
    Export,
}

/// Whether a binding's values are built to their declared types (§10).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Trust {
    Trusted,
    Untrusted,
}

impl Trust {
    /// The host builds a global's values and those of a module only it
    /// provides, which a specifier with a scheme the Fetch standard doesn't
    /// fetch names (`cloudflare:workers`, `node:fs`). A package, a relative
    /// path or a fetched URL is code the host loads, and an export is
    /// called by code the host runs.
    pub fn of(role: &Role) -> Trust {
        match role {
            Role::Import(field) if field == protocol::GLOBAL || host_scheme(field) => {
                Trust::Trusted
            }
            _ => Trust::Untrusted,
        }
    }
}

/// Whether `spec` is a URL whose scheme isn't one of the Fetch standard's
/// fetch schemes.
pub fn host_scheme(spec: &str) -> bool {
    let Some((scheme, _)) = spec.split_once(':') else {
        return false;
    };
    let mut chars = scheme.chars();
    chars.next().is_some_and(|c| c.is_ascii_alphabetic())
        && chars.all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'))
        && !["about", "blob", "data", "file", "http", "https"]
            .iter()
            .any(|f| scheme.eq_ignore_ascii_case(f))
}

/// A declared member with its key, as [`Keys::members`] lists them.
#[derive(Clone, Debug)]
pub struct Keyed<'a> {
    pub role: Role,
    pub trust: Trust,
    pub key: String,
    pub member: &'a Member,
    /// What the member is declared in; `None` for a top-level function.
    pub owner: Option<Owner<'a>>,
    /// Where the member's types resolve, with its type parameters in scope.
    pub cx: Context<'a>,
}

/// The declaration a member belongs to.
#[derive(Clone, Copy, Debug)]
pub enum Owner<'a> {
    /// A class or an interface.
    Class(&'a Class),
    /// An enum, of a static member.
    Enum(&'a Enum),
}

impl<'a> Owner<'a> {
    pub fn name(self) -> &'a str {
        match self {
            Owner::Class(c) => &c.name,
            Owner::Enum(e) => &e.name,
        }
    }
}

impl<'a> Keyed<'a> {
    /// The enclosing class or interface.
    pub fn class(&self) -> Option<&'a Class> {
        match self.owner {
            Some(Owner::Class(c)) => Some(c),
            _ => None,
        }
    }

    /// Where the owner's name resolves: the member's context without the
    /// type parameters in scope, one of which may have the class's name.
    pub fn owner_cx(&self) -> Context<'a> {
        Context {
            tparams: Vec::new(),
            assoc: Vec::new(),
            bounds: Vec::new(),
            ..self.cx.clone()
        }
    }
}

/// A constant member where it is declared (§6). It has no key and no role:
/// nothing is imported or exported for it.
#[derive(Clone, Debug)]
pub struct Constant<'a> {
    pub member: &'a Member,
    pub name: &'a str,
    pub ty: &'a Type,
    pub value: &'a Literal,
    /// What the constant is a static of; `None` for one of the top level
    /// or of a namespace.
    pub owner: Option<Owner<'a>>,
    /// Where it is declared, or its owner is.
    pub cx: Context<'a>,
}

impl<'a> Constant<'a> {
    fn of(m: &'a Member, owner: Option<Owner<'a>>, cx: &Context<'a>) -> Option<Constant<'a>> {
        let MemberKind::Const(name, value) = &m.kind else {
            return None;
        };
        Some(Constant {
            member: m,
            name,
            ty: &m.result,
            value,
            owner,
            cx: cx.clone(),
        })
    }
}

/// A declared member, as [`Keys::declared`] lists them.
#[derive(Clone, Debug)]
pub enum Declared<'a> {
    /// A call, with its key.
    Call(Keyed<'a>),
    /// A constant, which has none.
    Const(Constant<'a>),
}

fn calls(declared: Vec<Declared<'_>>) -> Vec<Keyed<'_>> {
    let call = |d| match d {
        Declared::Call(k) => Some(k),
        Declared::Const(_) => None,
    };
    declared.into_iter().filter_map(call).collect()
}

/// The import module field of a declaration (§5).
pub fn import_module(module: Option<&str>) -> &str {
    module.unwrap_or(protocol::GLOBAL)
}

/// A canonical path as a type spells it: one quoted name alone is
/// anchored (`."name"`), since unanchored it reads as a literal type.
pub fn as_type(mut path: String) -> String {
    let mut chars = path.char_indices().skip(1);
    let lone = path.starts_with('"')
        && loop {
            match chars.next() {
                Some((_, '\\')) => {
                    chars.next();
                }
                Some((i, '"')) => break i + 1 == path.len(),
                Some(_) => {}
                None => break false,
            }
        };
    if lone {
        path.insert(0, '.');
    }
    path
}

/// A name in canonical spelling: an identifier as is, anything else quoted
/// with no spaces (§3), so every key is a Wasm name any toolchain can spell.
fn name(s: &str) -> String {
    spaceless(text::name(s))
}

fn quote(s: &str) -> String {
    spaceless(text::quote(s))
}

/// Outside quotes canonical spelling has no spaces, so the ones left are a
/// quoted name's, written `\u{20}`.
fn spaceless(s: String) -> String {
    if s.contains(' ') {
        s.replace(' ', "\\u{20}")
    } else {
        s
    }
}

/// A declaration's location in canonical spelling: `"spec".Path` inside a
/// module block, the dotted path otherwise.
pub fn location(loc: &Location) -> String {
    let path: Vec<String> = loc.path.iter().map(|s| name(s)).collect();
    match &loc.module {
        Some(m) => format!("{}.{}", quote(m), path.join(".")),
        None => path.join("."),
    }
}

impl<'a> Keys<'a> {
    pub fn new(ir: &'a Ir) -> Keys<'a> {
        Keys::with_libs(ir, &[])
    }

    /// Keys of `ir`'s own members, with paths resolved against its libs.
    pub fn with_libs(ir: &'a Ir, libs: &[&'a Ir]) -> Keys<'a> {
        Keys {
            ir,
            libs: libs.to_vec(),
            symbols: Symbols::with_libs(ir, libs),
            expanding: RefCell::new(Vec::new()),
            naming: Cell::new(false),
        }
    }

    /// A path in canonical spelling: resolved to its declaration, or as
    /// written when it names a type parameter or nothing declared.
    pub fn path(&self, p: &Path, cx: &Context<'_>) -> String {
        match self.symbols.resolve(p, cx) {
            Some(Target::Decl(loc, _)) => location(loc),
            _ => spaceless(text::print_path(p)),
        }
    }

    fn list(&self, ts: &[Type], cx: &Context<'_>) -> String {
        let ts: Vec<String> = ts.iter().map(|t| self.ty(t, cx)).collect();
        ts.join(",")
    }

    fn operand(&self, t: &Type, cx: &Context<'_>) -> String {
        let s = self.ty(t, cx);
        // An alias spells as its type does, unless it's a back edge.
        match self.symbols.head(t, cx) {
            Type::Fn(f)
                if (f.result != Type::Unit || f.throws.is_some()) && s.starts_with("fn(") =>
            {
                format!("({s})")
            }
            _ if self.bare_union(t, cx) => format!("({s})"),
            _ => s,
        }
    }

    /// Whether `t` spells as a union's arms and no more: a union without
    /// an empty, or an alias of one that isn't a back edge.
    fn bare_union(&self, t: &Type, cx: &Context<'_>) -> bool {
        match t {
            Type::Union(_) => {
                let (_, undefined, null) = self.symbols.empties(t, cx);
                !(undefined || null)
            }
            Type::Named(r) => match self.symbols.unfold(r, cx) {
                Some((alias, u)) if !self.expanding.borrow().contains(&alias) => {
                    self.expanding.borrow_mut().push(alias);
                    let bare = self.bare_union(&u, cx);
                    self.expanding.borrow_mut().pop();
                    bare
                }
                _ => false,
            },
            _ => false,
        }
    }

    /// The arms of a union, as [`Symbols::union`] reads them, in order
    /// (§3). A union is parenthesized, and so is a function whose result
    /// would take the `|` after it.
    fn arms(&self, arms: &[Type], cx: &Context<'_>) -> String {
        let spelled: Vec<String> = arms
            .iter()
            .enumerate()
            .map(|(i, a)| {
                // An arm that is a union is read already: a union that
                // reaches itself reads on without end.
                if let Type::Union(inner) = a {
                    return format!("({})", self.arms(inner, cx));
                }
                let s = self.ty(a, cx);
                let absorbs = i + 1 < arms.len()
                    && s.starts_with("fn(")
                    && matches!(self.symbols.head(a, cx),
                        Type::Fn(f) if f.result != Type::Unit && f.throws.is_none());
                match absorbs || self.bare_union(a, cx) {
                    true => format!("({s})"),
                    false => s,
                }
            })
            .collect();
        spelled.join("|")
    }

    fn whole_vec(&self, t: &Type, cx: &Context<'_>) -> String {
        match t {
            Type::Nullable(..)
            | Type::Vec(_)
            | Type::Fn(_)
            | Type::View { .. }
            | Type::Union(_) => {
                format!("({})[]", self.ty(t, cx))
            }
            _ => format!("{}[]", self.ty(t, cx)),
        }
    }

    fn throws(&self, t: &Option<Path>, cx: &Context<'_>) -> String {
        match t {
            Some(p) => format!("|throws:{}", self.path(p, cx)),
            None => String::new(),
        }
    }

    /// A type in canonical spelling (§3): `Map<Str,f64>`, `arr<(u32,str)>`,
    /// `fn(Event)->unit|throws:KvError`. An alias spells as its expansion,
    /// but for a reference back into an alias being expanded, which spells
    /// as the alias (`fn(Next<f64>)` for `Next<f64>`).
    pub fn ty(&self, t: &Type, cx: &Context<'_>) -> String {
        match t {
            Type::Unit => "unit".into(),
            Type::Never => "never".into(),
            Type::Scalar(s) => s.name().into(),
            Type::Str => "str".into(),
            Type::Any => "Any".into(),
            Type::ScalarBox(s) => s.box_name().into(),
            Type::StrBox => "Str".into(),
            Type::BigInt => "bigint".into(),
            Type::Buffer => "buffer".into(),
            Type::BigIntBox => "BigInt".into(),
            Type::UnitBox => "Unit".into(),
            Type::Vec(t) => format!("{}[]", self.operand(t, cx)),
            Type::VecBox(t) => format!("Vec<{}>", self.ty(t, cx)),
            Type::Array(t) => format!("arr<{}>", self.ty(t, cx)),
            Type::ArrBox(t) => format!("Arr<{}>", self.ty(t, cx)),
            Type::Tuple(ts) if ts.len() == 1 => format!("({},)", self.ty(&ts[0], cx)),
            Type::Tuple(ts) => format!("({})", self.list(ts, cx)),
            Type::TupleBox(ts) => format!("Tuple<{}>", self.list(ts, cx)),
            Type::Future(t, e) if e.is_err() => format!("future<{}>", self.ty(t, cx)),
            Type::Future(t, e) => format!("future<{},{}>", self.ty(t, cx), self.path(e, cx)),
            Type::Fn(f) => {
                let mut ps: Vec<String> = f.params.iter().map(|t| self.ty(t, cx)).collect();
                if let (true, Some(last)) = (f.rest, ps.last_mut()) {
                    last.insert_str(0, "...");
                }
                let mut s = format!("fn({})", ps.join(","));
                if f.result != Type::Unit || f.throws.is_some() {
                    // An alias is spelled as what it names, and a back
                    // edge into one as its name.
                    let unfolded = match &f.result {
                        Type::Named(r) => self.symbols.unfold(r, cx),
                        _ => None,
                    };
                    let takes = |t: &Type| {
                        let last = match t {
                            Type::Union(arms) => arms.last(),
                            t => Some(t),
                        };
                        last.is_some_and(|t| {
                            self.ty(t, cx).starts_with("fn(")
                                && matches!(self.symbols.head(t, cx),
                                    Type::Fn(g) if g.throws.is_none())
                        })
                    };
                    let absorbs = match unfolded {
                        Some((alias, _)) if self.expanding.borrow().contains(&alias) => false,
                        Some((alias, t)) => {
                            self.expanding.borrow_mut().push(alias);
                            let absorbs = takes(&self.symbols.head(&t, cx));
                            self.expanding.borrow_mut().pop();
                            absorbs
                        }
                        None => takes(&f.result),
                    };
                    if absorbs && f.throws.is_some() {
                        let _ = write!(s, "->({})", self.ty(&f.result, cx));
                    } else {
                        let _ = write!(s, "->{}", self.ty(&f.result, cx));
                    }
                }
                s.push_str(&self.throws(&f.throws, cx));
                s
            }
            Type::View { elem, .. } if **elem == Type::Buffer => "*buffer".into(),
            Type::View { mutable, elem } => {
                let m = if *mutable { "mut:" } else { "" };
                format!("*{m}{}", self.whole_vec(elem, cx))
            }
            Type::Nullable(..) | Type::Union(_) => {
                let (t, undefined, null) = self.symbols.empties(t, cx);
                let mut s = match &t {
                    Type::Union(arms) if undefined || null => {
                        format!("({})", self.arms(arms, cx))
                    }
                    Type::Union(arms) => self.arms(arms, cx),
                    _ => self.operand(&t, cx),
                };
                if undefined {
                    s.push('?');
                }
                if null {
                    s.push('!');
                }
                s
            }
            Type::Lit(l) => spaceless(text::print_type(&Type::Lit(l.clone()))),
            Type::Index(m, k, _) => format!("{}[{}]", self.operand(m, cx), self.ty(k, cx)),
            Type::Named(r) => {
                let mut erased = None;
                if let Some((alias, t)) = self.symbols.unfold(r, cx) {
                    if !self.expanding.borrow().contains(&alias) {
                        self.expanding.borrow_mut().push(alias);
                        let s = self.ty(&t, cx);
                        self.expanding.borrow_mut().pop();
                        return s;
                    }
                    if self.naming.get() {
                        erased = self.symbols.grown(r, cx);
                    }
                }
                let r = erased.as_ref().unwrap_or(r);
                let mut s = as_type(self.path(&r.path, cx));
                if !r.args.is_empty() {
                    let _ = write!(s, "<{}>", self.list(&r.args, cx));
                }
                s
            }
        }
    }

    /// A type as its operations name it (§13): [`Keys::ty`], but that the
    /// back-edge of an alias whose recursion grows spells as its erased
    /// reading, each type parameter `Any`. A key spells it as written.
    pub fn name(&self, t: &Type, cx: &Context<'_>) -> String {
        let was = self.naming.replace(true);
        let s = self.ty(t, cx);
        self.naming.set(was);
        s
    }

    /// A member's key (§6); a constant has none. `owner` is the full path
    /// of the enclosing class, or of the enclosing namespaces for a
    /// top-level member. `targs` are a mono-concretized variant's type
    /// arguments, the class's then the member's; parameters keep their
    /// declared spelling.
    pub fn member(
        &self,
        owner: &[&str],
        in_class: bool,
        m: &Member,
        targs: &[Type],
        cx: &Context<'_>,
    ) -> Option<String> {
        let mname = match &m.kind {
            MemberKind::Method(n) => name(n),
            MemberKind::Get(n) => format!("get:{}", name(n)),
            MemberKind::Set(n) => format!("set:{}", name(n)),
            MemberKind::New(None) => "new".into(),
            MemberKind::New(Some(n)) => format!("new:{}", name(n)),
            MemberKind::Const(..) => return None,
        };
        let instance = in_class && !m.is_static && !matches!(m.kind, MemberKind::New(_));
        let mut s = String::new();
        if !owner.is_empty() {
            let segs: Vec<String> = owner.iter().map(|s| name(s)).collect();
            s.push_str(&segs.join("."));
            s.push(if instance { '#' } else { '.' });
        }
        s.push_str(&mname);
        if !targs.is_empty() {
            let _ = write!(s, "<{}>", self.list(targs, cx));
        }
        s.push_str(&self.params(m, m.params.iter().map(|p| &p.ty), cx));
        Some(s)
    }

    /// The parameter list of `m`'s key with `tys` as its parameters' types:
    /// a rest parameter is spelled as a function type's is (`...arr<T>`).
    pub fn params<'t>(
        &self,
        m: &Member,
        tys: impl IntoIterator<Item = &'t Type>,
        cx: &Context<'_>,
    ) -> String {
        let rest = |p: &Param| if p.rest { "..." } else { "" };
        let params: Vec<String> = (m.params.iter().zip(tys))
            .map(|(p, t)| format!("{}{}", rest(p), self.ty(t, cx)))
            .collect();
        format!("({})", params.join(","))
    }

    /// Every declared member in declaration order: a call with its key and
    /// role, and a constant. Statics and constructors of a module
    /// declaration that the block doesn't export have no JS value (§5),
    /// and are left out.
    pub fn declared(&self) -> Vec<Declared<'a>> {
        let mut out = Vec::new();
        self.walk(&self.ir.items, &Context::default(), false, None, &mut out);
        out
    }

    /// Every declared call with its key and role, in declaration order:
    /// [`Keys::declared`] without the constants, which have no key.
    pub fn members(&self) -> Vec<Keyed<'a>> {
        calls(self.declared())
    }

    /// The members of the libs: imports the lib's bindings share with the
    /// IR's (§5). Each is in its lib's scope, so it has the key and the
    /// types it has in the lib alone.
    pub fn lib_members(&self) -> Vec<Keyed<'a>> {
        let mut out = Vec::new();
        for (i, lib) in self.libs.iter().enumerate() {
            let cx = Context {
                lib: Some(i),
                ..Context::default()
            };
            self.walk(&lib.items, &cx, false, None, &mut out);
        }
        calls(out)
    }

    fn walk(
        &self,
        items: &'a [Decl],
        cx: &Context<'a>,
        exported: bool,
        module_exports: Option<&HashSet<&'a str>>,
        out: &mut Vec<Declared<'a>>,
    ) {
        let reachable = |top: &str| match (cx.module, module_exports) {
            (None, _) => true,
            (Some(_), Some(names)) => names.contains(top),
            (Some(_), None) => false,
        };
        let module_field = import_module(cx.module).to_string();
        for d in items {
            match d {
                Decl::Namespace(n) => {
                    let mut inner = cx.clone();
                    inner.namespace.push(&n.name);
                    self.walk(&n.items, &inner, exported || n.export, module_exports, out);
                }
                Decl::Module(m) => {
                    let names: HashSet<&str> = m
                        .exports
                        .iter()
                        .flatten()
                        .map(|e| e.name.as_str())
                        .collect();
                    let inner = Context {
                        module: Some(&m.spec),
                        lib: cx.lib,
                        ..Context::default()
                    };
                    self.walk(&m.items, &inner, false, Some(&names), out);
                }
                // Nothing of a `type interface` binds (§4).
                Decl::Class(c) if c.type_level => {}
                Decl::Class(c) => {
                    let mut owner = cx.namespace.clone();
                    owner.push(&c.name);
                    let class_cx = cx.with_class(c);
                    let statics = reachable(owner[0]);
                    for m in &c.members {
                        let instance = !m.is_static && !matches!(m.kind, MemberKind::New(_));
                        // A constructor through another value reaches that,
                        // and an object constructor needs none.
                        let js = &m.meta.attrs.js;
                        let through = js.new_value().is_some() || js.object().is_some();
                        if !instance && !statics && !through {
                            continue;
                        }
                        let mcx = class_cx.with_tparams(&m.tparams);
                        let of = Some(Owner::Class(c));
                        let Some(key) = self.member(&owner, true, m, &[], &mcx) else {
                            out.extend(Constant::of(m, of, cx).map(Declared::Const));
                            continue;
                        };
                        let role = if c.export || exported {
                            Role::Export
                        } else {
                            Role::Import(module_field.clone())
                        };
                        out.push(Declared::Call(Keyed {
                            trust: Trust::of(&role),
                            role,
                            key,
                            member: m,
                            owner: of,
                            cx: mcx,
                        }));
                    }
                }
                Decl::Member(m) => {
                    // An export list names a member by its JS name too (§5).
                    let reached = match cx.namespace.first() {
                        Some(top) => reachable(top),
                        None => [m.meta.attrs.js.rename(), m.kind.name()]
                            .into_iter()
                            .flatten()
                            .any(reachable),
                    };
                    if !reached {
                        continue;
                    }
                    let mcx = cx.with_tparams(&m.tparams);
                    let Some(key) = self.member(&cx.namespace, false, m, &[], &mcx) else {
                        out.extend(Constant::of(m, None, cx).map(Declared::Const));
                        continue;
                    };
                    let role = if exported || m.export {
                        Role::Export
                    } else {
                        Role::Import(module_field.clone())
                    };
                    out.push(Declared::Call(Keyed {
                        trust: Trust::of(&role),
                        role,
                        key,
                        member: m,
                        owner: None,
                        cx: mcx,
                    }));
                }
                Decl::Alias(_) | Decl::Struct(_) => {}
                Decl::Enum(e) => {
                    let mut owner = cx.namespace.clone();
                    owner.push(&e.name);
                    if !reachable(owner[0]) {
                        continue;
                    }
                    for m in &e.members {
                        let mcx = cx.with_tparams(&m.tparams);
                        let of = Some(Owner::Enum(e));
                        let Some(key) = self.member(&owner, true, m, &[], &mcx) else {
                            out.extend(Constant::of(m, of, cx).map(Declared::Const));
                            continue;
                        };
                        let role = if exported {
                            Role::Export
                        } else {
                            Role::Import(module_field.clone())
                        };
                        out.push(Declared::Call(Keyed {
                            trust: Trust::of(&role),
                            role,
                            key,
                            member: m,
                            owner: of,
                            cx: mcx,
                        }));
                    }
                }
            }
        }
    }
}
