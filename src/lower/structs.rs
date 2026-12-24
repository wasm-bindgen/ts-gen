//! `@tw-struct`: the dictionaries that lower to a `struct` (IR.md §4),
//! which crosses by value, in place of an interface.
//!
//! A copy has no identity, so nothing is a struct but what the source
//! tags, and a tagged declaration the IR has no struct for stays what it
//! is, with a warning that says why. Its own shape says which, and of
//! what names it only a declaration that extends it and is no struct: a
//! use the IR has no form for, the arm of a `@throws`, a key or an
//! index, is read without the struct where it is lowered, and warned of
//! there. What the source's shape decides is decided before anything is
//! lowered ([`Lowerer::index_structs`]), as every use of the type reads
//! it. What only the IR shows, a struct that reaches itself, is found
//! once it is lowered ([`reaching`]), and the lowering starts over
//! without it.

use std::collections::HashSet;

use indexmap::IndexMap;
use ts_gen_abi::ir as abi;
use ts_gen_abi::resolve::{Context, Location, Symbols, Target, TypeDecl};
use ts_gen_abi::text::print_path;

use super::types::{unboxed, Tcx};
use super::{names, Lowerer, Place};
use crate::context::TypeId;
use crate::ir::{InterfaceDecl, Member, Throws, TypeKind, TypeRef};
use crate::parse::docs::{Stated, STRUCT_TAG};
use crate::parse::scope::Binding;

/// What a declaration left as it is lowers to, as a warning names it.
fn kind(kind: &TypeKind) -> &'static str {
    match kind {
        TypeKind::Class(_) => "a class",
        TypeKind::Interface(_) | TypeKind::DiscriminatedUnion(_) => "an interface",
        TypeKind::TypeAlias(_) => "an alias",
        TypeKind::StringEnum(_) | TypeKind::NumericEnum(_) | TypeKind::TsEnum(_) => "an enum",
        TypeKind::Function(_) => "a function",
        TypeKind::Variable(_) => "a variable",
        TypeKind::Namespace(_) => "a namespace",
    }
}

/// The JS name of a member, and its doc.
fn member_doc(m: &Member) -> (&str, &Option<String>) {
    match m {
        Member::Getter(g) => (&g.js_name, &g.doc),
        Member::Setter(s) => (&s.js_name, &s.doc),
        Member::Method(m) => (&m.js_name, &m.doc),
        Member::Constructor(c) => ("constructor", &c.doc),
        Member::StaticGetter(g) => (&g.js_name, &g.doc),
        Member::StaticSetter(s) => (&s.js_name, &s.doc),
        Member::StaticMethod(m) => (&m.js_name, &m.doc),
        Member::IndexSignature(_) => ("", &None),
    }
}

/// The structs the `with` libs declare, by dotted path.
pub(super) fn of_libs(libs: &[abi::Ir]) -> HashSet<String> {
    fn walk(prefix: &str, items: &[abi::Decl], out: &mut HashSet<String>) {
        for d in items {
            match d {
                abi::Decl::Struct(s) => {
                    out.insert(format!("{prefix}{}", s.name));
                }
                abi::Decl::Namespace(n) => walk(&format!("{prefix}{}.", n.name), &n.items, out),
                _ => {}
            }
        }
    }
    let mut out = HashSet::new();
    for lib in libs.iter().filter(|lib| lib.lib.is_some()) {
        walk("", &lib.items, &mut out);
    }
    out
}

impl<'a> Lowerer<'a> {
    /// Every declaration, a namespace's after it, with its name as the
    /// source writes it from the top.
    fn named_decls(&self, id: TypeId, prefix: &str, out: &mut Vec<(TypeId, String)>) {
        let decl = self.gctx.get_type(id);
        let Some(name) = crate::parse::binding_name(&decl.kind) else {
            return;
        };
        let name = format!("{prefix}{name}");
        if out.iter().any(|(seen, _)| *seen == id) {
            return;
        }
        out.push((id, name.clone()));
        if let TypeKind::Namespace(ns) = &decl.kind {
            for &child in &ns.declarations {
                self.named_decls(child, &format!("{name}."), out);
            }
        }
    }

    /// Decides which of the declarations tagged `@tw-struct` are structs,
    /// and warns of each that isn't.
    pub(super) fn index_structs(&mut self) {
        let mut decls = Vec::new();
        for &id in &self.module.types {
            self.named_decls(id, "", &mut decls);
        }
        let mut unfit: IndexMap<TypeId, String> = IndexMap::new();
        for (id, name) in &decls {
            let decl = self.gctx.get_type(*id);
            let members = match &decl.kind {
                TypeKind::Class(c) => &c.members[..],
                TypeKind::Interface(i) => &i.members[..],
                TypeKind::DiscriminatedUnion(d) => &d.members[..],
                _ => &[],
            };
            let mut warned = HashSet::new();
            for (member, doc) in members.iter().map(member_doc) {
                if Stated::of(doc).record && warned.insert(member) {
                    self.warn(format!(
                        "`{name}.{member}`: `{STRUCT_TAG}` is a declaration's, and states nothing of a member"
                    ));
                }
            }
            if !Stated::of(&decl.doc).record {
                continue;
            }
            // A lib declares its roots alone, and the rest as it is used.
            let root = |lib: &super::LibOptions| lib.roots.contains(name);
            if !self.opts.lib.as_ref().is_none_or(root) {
                continue;
            }
            let found = self.left_out.structs.get(id).cloned();
            let found = found.or_else(|| self.struct_unfit(*id));
            match found {
                Some(why) => {
                    unfit.insert(*id, why);
                }
                None => {
                    self.structs.insert(*id);
                }
            }
        }
        // An interface of the IR extends no struct, so what one that
        // isn't a struct extends isn't one either: all that the rest of
        // the input says of whether a declaration is a struct.
        loop {
            let mut left = Vec::new();
            for (id, name) in &decls {
                if self.structs.contains(id) {
                    continue;
                }
                let extends = match &self.gctx.get_type(*id).kind {
                    TypeKind::Class(c) => &c.extends,
                    TypeKind::Interface(i) => &i.extends,
                    _ => continue,
                };
                let parents = extends.iter().filter_map(|h| self.heritage_decl(h));
                left.extend(parents.map(|p| (p, name)));
            }
            left.retain(|(p, _)| self.structs.contains(p));
            if left.is_empty() {
                break;
            }
            for (parent, name) in left {
                if self.structs.remove(&parent) {
                    let why = format!("`{name}` extends it, and is no struct");
                    unfit.insert(parent, why);
                }
            }
        }
        for (id, name) in &decls {
            if let Some(why) = unfit.get(id) {
                let kind = kind(&self.gctx.get_type(*id).kind);
                self.warn(format!(
                    "`{name}`: `{STRUCT_TAG}` leaves it {kind}, as {why}"
                ));
            }
        }
    }

    /// Why the source's declaration `id` is no struct, if it's none: a
    /// struct is one object type of properties alone, each read and
    /// named by a string, with no type parameters.
    fn struct_unfit(&self, id: TypeId) -> Option<String> {
        let i = match &self.gctx.get_type(id).kind {
            TypeKind::Interface(i) => i,
            TypeKind::DiscriminatedUnion(_) => {
                return Some("it is a discriminated union, and a struct is one object type".into())
            }
            _ => {
                return Some("a struct is an interface, or an alias of one object type".into());
            }
        };
        if self.gctx.scopes.is_joined(i.body_scope) {
            return Some(
                "it is a union or an intersection of object types, and a struct is one".into(),
            );
        }
        if !i.type_params.is_empty() {
            return Some("a struct has no type parameters".into());
        }
        if !i.construct.is_empty() {
            return Some("it has a construct signature, and a struct has properties alone".into());
        }
        let other = i.members.iter().find_map(|m| match m {
            Member::Method(m) => Some(format!("its `{}` is a method", m.js_name)),
            Member::StaticMethod(m) => Some(format!("its `{}` is static", m.js_name)),
            Member::StaticGetter(g) => Some(format!("its `{}` is static", g.js_name)),
            Member::StaticSetter(s) => Some(format!("its `{}` is static", s.js_name)),
            Member::Constructor(_) => Some("it has a construct signature".into()),
            Member::Getter(_) | Member::Setter(_) | Member::IndexSignature(_) => None,
        });
        if let Some(other) = other {
            return Some(format!("{other}, and a struct has properties alone"));
        }
        let mut props = Vec::new();
        if let Err(why) = self.struct_props(id, 0, &mut props) {
            return Some(why);
        }
        if props.is_empty() {
            return Some("it has no properties".into());
        }
        // Whatever else the classification finds.
        (!self.is_dictionary(id, 0)).then(|| "it is no dictionary".into())
    }

    /// The properties of the interface `id` and of those it extends, into
    /// `props`, or what keeps the struct from having them as its fields.
    fn struct_props(
        &self,
        id: TypeId,
        depth: usize,
        props: &mut Vec<String>,
    ) -> Result<(), String> {
        let gctx = self.gctx;
        let TypeKind::Interface(i) = &gctx.get_type(id).kind else {
            return Ok(());
        };
        let of = match depth {
            0 => "it".to_string(),
            _ => format!("its parent `{}`", i.js_name),
        };
        for h in &i.extends {
            let cx = Tcx::new(h.scope, &Place::default(), "");
            let written = h.type_ref.format_ts();
            let parent = self.parent_id(&h.type_ref, &cx);
            let parent = parent.filter(|p| !gctx.builtin_type_ids.contains(p));
            let dictionary = parent.filter(|p| match &gctx.get_type(*p).kind {
                TypeKind::Interface(p) => {
                    let plain = |m: &Member| {
                        matches!(
                            m,
                            Member::Getter(_) | Member::Setter(_) | Member::IndexSignature(_)
                        )
                    };
                    p.members.iter().all(plain) && p.construct.is_empty()
                }
                _ => false,
            });
            let Some(parent) = dictionary.filter(|_| depth < 16) else {
                return Err(format!(
                    "its parent `{written}` isn't a dictionary of the input, whose properties a struct has as its own"
                ));
            };
            self.struct_props(parent, depth + 1, props)?;
        }
        if let Some(keyed) = self.symbol_members(id, &i.js_name).first() {
            let (name, _) = member_doc(keyed);
            return Err(format!(
                "{of} has `{name}`, keyed by a symbol, and a field is named by a string"
            ));
        }
        for m in &i.members {
            match m {
                Member::IndexSignature(_) => {
                    return Err(format!(
                        "{of} has an index signature, and a struct has the fields it declares alone"
                    ));
                }
                Member::Getter(g) if !props.contains(&g.js_name) => props.push(g.js_name.clone()),
                Member::Setter(s) => {
                    let read =
                        |m: &Member| matches!(m, Member::Getter(g) if g.js_name == s.js_name);
                    if !props.contains(&s.js_name) && !i.members.iter().any(read) {
                        return Err(format!(
                            "{of} writes `{}` and never reads it, and a field is read",
                            s.js_name
                        ));
                    }
                }
                _ => {}
            }
        }
        Ok(())
    }

    /// The struct the interface `id` is: a field per property, a
    /// parent's before its own, of the type its getter reads. `None`
    /// where it has none after all, which is noted for the lowering to
    /// start over without it.
    pub(super) fn struct_decl(
        &mut self,
        id: TypeId,
        i: &'a InterfaceDecl,
        doc: Option<String>,
    ) -> Option<abi::Struct> {
        let place = self.info[&id].place.clone();
        let name = self.info[&id].name.clone();
        let cx = Tcx::owned(i.body_scope, &place, &i.js_name, &name);
        let props = match self.properties(id, &cx, 0) {
            Ok(props) => props,
            Err(why) => {
                self.unfit.push((id, why));
                return None;
            }
        };
        let mut fields = Vec::new();
        for p in props {
            let read = p.read;
            let cx = p.cx.at(read.scope);
            let doc = names::doc(&read.doc);
            let getter = self.getter(
                &read.js_name,
                &read.type_ref,
                read.optional,
                &Throws::None,
                doc,
                false,
                &cx,
            );
            // One that holds no value is warned of, and is no field.
            let Some(getter) = getter else { continue };
            // A parent's type parameter reads as the box its argument
            // is, which a generic's member has: a field has the value.
            let written = read.type_ref.split_empties();
            let written = written.as_ref().map_or(&read.type_ref, |(t, _)| t);
            let open = matches!(written.as_ident(), Some(name)
            if cx.subst.contains_key(name)
                && matches!(
                    self.gctx.scopes.resolve_binding(cx.scope, name),
                    Some(Binding::TypeParam)
                ));
            fields.push(abi::Field {
                meta: abi::Meta {
                    doc: getter.meta.doc,
                    ..Default::default()
                },
                name: read.js_name.clone(),
                ty: match open {
                    true => unboxed(getter.result),
                    false => getter.result,
                },
            });
        }
        if fields.is_empty() {
            let why = "none of its properties holds a value".to_string();
            self.unfit.push((id, why));
            return None;
        }
        Some(abi::Struct {
            meta: abi::Meta {
                doc,
                ..Default::default()
            },
            name,
            fields,
        })
    }

    /// Whether the source's declaration `id` is a struct.
    pub(crate) fn is_struct_decl(&self, id: TypeId) -> bool {
        self.structs.contains(&id)
    }

    /// Whether `t` as the source writes it names a struct, itself or
    /// through its aliases.
    pub(crate) fn names_struct(&self, t: &TypeRef, cx: &Tcx) -> bool {
        (self.parent_id(t, cx)).is_some_and(|id| self.structs.contains(&id))
    }

    /// Whether `t`, read at `from`, names a struct.
    pub(crate) fn is_struct(&self, t: &abi::Type, from: &Place) -> bool {
        match (self.type_key(t, from), t) {
            (Some(k), _) => self.struct_keys.contains_key(&k),
            (None, abi::Type::Named(r)) => self.is_lib_struct(&r.path.segments.join(".")),
            (None, _) => false,
        }
    }

    /// The classes a `@throws` names without its structs: what is thrown
    /// is told from another error by an `instance` test and caught as the
    /// object it is, and a struct has no test and no identity.
    pub(super) fn thrown_classes(&mut self, classes: &mut Vec<abi::Path>, from: &Place) {
        classes.retain(|c| {
            let named = abi::Type::Named(abi::TypeRef {
                path: c.clone(),
                args: Vec::new(),
            });
            if !self.is_struct(&named, from) {
                return true;
            }
            // The input's by its path from the top, wherever it is thrown.
            let key = self.type_key(&named, from);
            let (declared, path) = match key.filter(|k| self.struct_keys.contains_key(k)) {
                Some((_, path)) => ("it is", path),
                None => ("a lib declares it", c.segments.clone()),
            };
            self.warn(format!(
                "`@throws {{{}}}`: {declared} a struct, which has no `instance` test, so it is left out",
                path.join(".")
            ));
            false
        });
    }

    /// Whether a `with` lib declares `name`, a dotted path, as a struct.
    pub(super) fn is_lib_struct(&self, name: &str) -> bool {
        self.lib_structs.contains(name)
    }

    /// The source's declaration of each struct of `ir` that reaches
    /// itself, with why it is none.
    pub(super) fn reaching_structs(&self, ir: &abi::Ir) -> Vec<(TypeId, String)> {
        if self.structs.is_empty() {
            return Vec::new();
        }
        let libs: Vec<&abi::Ir> = self.opts.with.iter().collect();
        let symbols = Symbols::with_libs(ir, &libs);
        let mut out = Vec::new();
        for &id in &self.structs {
            let Some(info) = self.info.get(&id) else {
                continue;
            };
            let mut path = info.place.ns.clone();
            path.push(info.name.clone());
            let at = Location {
                module: info.place.module.clone(),
                path,
            };
            if let Some(field) = reaching(&symbols, &at) {
                out.push((
                    id,
                    format!(
                        "its `{field}` reaches `{}` itself, which has no layout",
                        info.name
                    ),
                ));
            }
        }
        // In the order the source declares them.
        out.sort_by_key(|(id, _)| id.index());
        out
    }
}

/// The first field of the struct at `at` whose type reaches the struct
/// (IR.md §4): through anything that is laid out with it, which an
/// argument of a class or an interface isn't. As the validator finds it.
fn reaching(symbols: &Symbols<'_>, at: &Location) -> Option<String> {
    let Some((_, TypeDecl::Struct(s))) = symbols.resolve_decl(&at.absolute(), &Context::default())
    else {
        return None;
    };
    let cx = at.context();
    let mut walk = Walk::default();
    let reaches = |f: &&abi::Field| reaches(symbols, &f.ty, &cx, at, &mut walk);
    s.fields.iter().find(reaches).map(|f| f.name.clone())
}

/// What a search for a struct has gone through: the aliases it is
/// inside, the structs and enums it is reading, and those it has read
/// outside any alias. One read inside an alias is read again outside it,
/// where the alias unfolds.
#[derive(Default)]
struct Walk {
    aliases: Vec<String>,
    on: Vec<String>,
    seen: HashSet<String>,
}

impl Walk {
    /// Whether `key` is still to read.
    fn enter(&mut self, key: String) -> bool {
        if self.on.contains(&key) || self.seen.contains(&key) {
            return false;
        }
        if self.aliases.is_empty() {
            self.seen.insert(key.clone());
        }
        self.on.push(key);
        true
    }
}

fn reaches(
    symbols: &Symbols<'_>,
    t: &abi::Type,
    cx: &Context<'_>,
    at: &Location,
    walk: &mut Walk,
) -> bool {
    use abi::Type as T;
    let any =
        |ts: &[abi::Type], walk: &mut Walk| ts.iter().any(|t| reaches(symbols, t, cx, at, walk));
    let named = |path: &abi::Path| {
        T::Named(abi::TypeRef {
            path: path.clone(),
            args: Vec::new(),
        })
    };
    match t {
        T::Array(e) | T::ArrBox(e) | T::Nullable(e, _) => reaches(symbols, e, cx, at, walk),
        T::Future(e, rejects) => {
            reaches(symbols, e, cx, at, walk) || reaches(symbols, &named(rejects), cx, at, walk)
        }
        T::Tuple(ts) | T::TupleBox(ts) | T::Union(ts) => any(ts, walk),
        T::Fn(f) => {
            any(&f.params, walk)
                || reaches(symbols, &f.result, cx, at, walk)
                || (f.throws.as_ref())
                    .is_some_and(|thrown| reaches(symbols, &named(thrown), cx, at, walk))
        }
        T::Index(..) => {
            let erased = ts_gen_abi::keyed::erased(symbols, t, cx);
            erased != *t && reaches(symbols, &erased, cx, at, walk)
        }
        T::Named(r) => {
            if let Some((alias, target)) = symbols.unfold(r, cx) {
                let alias = print_path(&alias);
                if walk.aliases.contains(&alias) {
                    return false;
                }
                walk.aliases.push(alias);
                let found = reaches(symbols, &target, cx, at, walk);
                walk.aliases.pop();
                return found;
            }
            let Some(Target::Decl(loc, decl)) = symbols.resolve(&r.path, cx) else {
                return false;
            };
            if loc == at {
                return true;
            }
            let inside = symbols.inside(&r.path, cx).unwrap_or_default();
            let key = print_path(&symbols.absolute_path(&r.path, cx));
            let held: Vec<abi::Type> = match decl {
                TypeDecl::Struct(s) => s.fields.iter().map(|f| f.ty.clone()).collect(),
                TypeDecl::Enum(e) => {
                    let parents = e.extends.iter().map(named);
                    let payloads = e.arms.iter().flat_map(|a| &a.payload).cloned();
                    parents.chain(payloads).collect()
                }
                TypeDecl::Class(_) | TypeDecl::Alias(_) => return false,
            };
            if !walk.enter(key) {
                return false;
            }
            let found = (held.iter()).any(|t| reaches(symbols, t, &inside, at, walk));
            walk.on.pop();
            found
        }
        _ => false,
    }
}
