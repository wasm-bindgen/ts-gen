//! Declarations and their members, with overload expansion (IR.md §6, §7).
//!
//! A TypeScript signature becomes one IR overload per combination of its
//! parameters' arms: each union member is an arm, `null` rides on a value
//! arm as `T!`, and trailing omittable parameters give arity
//! overloads. Constants move
//! into `@js(args = (...))`. Overloads whose keys still collide are renamed
//! after their constants.

use std::collections::{HashMap, HashSet};

use ts_gen_abi::ir as abi;
use ts_gen_abi::ir::JsEntries;
use ts_gen_abi::naming;
use ts_gen_abi::resolve::Location;
use ts_gen_abi::text::print_type;

use super::types::{
    boxed, int_carrier, num_literal, pair_typed_arrays, split_empties, with_empties, Leaf, Leaves,
    Read, Site, Tcx,
};
use super::{names, Lowerer, Place};
use crate::context::TypeId;
use crate::ir::{
    ClassDecl, ConstructorMember, DiscriminatedUnionDecl, FunctionDecl, GetterMember, Heritage,
    InterfaceClassification, InterfaceDecl, Member, NumericEnumDecl, Param, SetterMember,
    SharedMemory, SliceModeHint, StringEnumDecl, Throws, TypeKind, TypeParam, TypeRef,
    VariableDecl,
};
use crate::parse::docs::Stated;
use crate::parse::scope::{Binding, ScopeId};

/// One arm of a parameter.
#[derive(Clone, Debug, PartialEq)]
enum Arm {
    Value(abi::Type),
    Const(abi::Literal),
    Undefined,
}

/// One TypeScript signature to expand.
pub(crate) struct Sig<'s> {
    pub params: &'s [Param],
    pub scope: ScopeId,
}

/// The type arguments giving a dictionary parameter's literal fields, and
/// the fields a call fills.
type LiteralFields = (Vec<usize>, Vec<(String, abi::Expr)>);

/// One expanded overload's parameters and JS argument list.
struct Variant {
    params: Vec<abi::Param>,
    args: Vec<abi::Expr>,
    /// Whether `args` differs from the parameters in order.
    shaped: bool,
    slots: Vec<Slot>,
    /// The objects the bridge makes for the call.
    lets: Vec<abi::JsEntry>,
}

/// A source position of an overload's JS argument list, for naming it
/// when its key collides.
#[derive(Clone, Debug)]
pub(crate) enum Slot {
    Param {
        name: String,
        ty: abi::Type,
        rest: bool,
        /// The string literal the TS parameter type passes as a type
        /// argument (`KVNamespaceGetOptions<"json">`), which the IR type
        /// erases but which tells overloads apart.
        tag: Option<String>,
    },
    Const {
        name: String,
        value: abi::Literal,
    },
}

/// A member, with the argument list it was expanded from.
#[derive(Clone, Debug)]
pub(crate) struct Overload {
    pub member: abi::Member,
    slots: Vec<Slot>,
}

impl Overload {
    /// A member whose arguments are its parameters.
    pub(crate) fn plain(member: abi::Member) -> Overload {
        let slots = member
            .params
            .iter()
            .map(|p| Slot::Param {
                name: p.name.clone(),
                ty: p.ty.clone(),
                rest: false,
                tag: None,
            })
            .collect();
        Overload { member, slots }
    }
}

/// The interfaces a class implements.
#[derive(Default)]
struct Implemented<'a> {
    /// As the IR names them.
    implements: Vec<abi::TypeRef>,
    /// As the source does, whose members the class is given.
    of: Vec<&'a Heritage>,
    /// The class it extends, as the source names it.
    inherited: Vec<&'a Heritage>,
}

/// What of a property a member declares: its read, its write, or all of
/// it, as a method and element access by one key type do.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Part {
    Get,
    Set,
    All,
}

/// The property of an object an instance member is, by its JS name, and
/// what of it; none for a static and a constructor.
fn slot(m: &Member) -> Option<(String, Part)> {
    match m {
        Member::Getter(g) => Some((g.js_name.clone(), Part::Get)),
        Member::Setter(s) => Some((s.js_name.clone(), Part::Set)),
        Member::Method(m) => Some((m.js_name.clone(), Part::All)),
        Member::IndexSignature(i) if !i.is_static => {
            Some((format!("[{}]", i.key_type.format_ts()), Part::All))
        }
        Member::IndexSignature(_)
        | Member::Constructor(_)
        | Member::StaticGetter(_)
        | Member::StaticSetter(_)
        | Member::StaticMethod(_) => None,
    }
}

/// The properties a class has a declaration of, and the names of those
/// an interface it implements declares.
#[derive(Default)]
struct Taken(HashSet<(String, Part)>, HashSet<String>);

impl Taken {
    /// Whether `slot` is declared: its part, or the property as a whole.
    fn has(&self, (name, part): &(String, Part)) -> bool {
        [Part::Get, Part::Set, Part::All]
            .into_iter()
            .filter(|p| p == part || *p == Part::All || *part == Part::All)
            .any(|p| self.0.contains(&(name.clone(), p)))
    }

    /// A class's own declaration of a property is all of it.
    fn own<'m>(&mut self, members: impl IntoIterator<Item = &'m Member>) {
        let slots = members.into_iter().filter_map(slot);
        self.0.extend(slots.map(|(name, _)| (name, Part::All)));
    }
}

/// What a member is, for building it from variants.
#[derive(Clone)]
pub(crate) enum Form {
    Method(String),
    Ctor,
    Set(String),
}

impl<'a> Lowerer<'a> {
    fn this_type(
        &self,
        id: TypeId,
        tparams: &[abi::TypeParam],
        place: &Place,
    ) -> Option<abi::Type> {
        let info = self.info.get(&id)?;
        Some(abi::Type::Named(abi::TypeRef {
            path: self.path_to(&info.place, &info.name, place),
            args: tparams
                .iter()
                .map(|p| abi::Type::named([p.name.as_str()]))
                .collect(),
        }))
    }

    fn decl_meta(&self, id: TypeId, doc: Option<String>, js: &str) -> abi::Meta {
        let name = &self.info[&id].name;
        let js = self.exported_names.get(&id).map_or(js, String::as_str);
        abi::Meta {
            doc,
            attrs: abi::Attrs {
                js: names::rename(name, js).into_iter().collect(),
                ..Default::default()
            },
            ..Default::default()
        }
    }

    pub(crate) fn class(&mut self, id: TypeId, c: &ClassDecl, doc: Option<String>) -> abi::Class {
        let place = self.info[&id].place.clone();
        let ir = self.info[&id].name.clone();
        let tparams = self.tparams(
            &c.type_params,
            c.body_scope,
            &place,
            Some(&c.js_name),
            Some(&ir),
        );
        let mut cx = Tcx::owned(c.body_scope, &place, &c.js_name, &ir);
        cx.subst = self.defaults(&c.type_params, &cx);
        cx.this = self.this_type(id, &tparams, &place);
        // A body that is a construct signature's scope is the instance its
        // result describes, where its type parameters read as they do in
        // the constructor.
        let signature = c.members.iter().find_map(|m| match m {
            Member::Constructor(k) if k.scope == c.body_scope => Some(&k.type_params),
            _ => None,
        });
        if let Some(own) = signature.filter(|own| !own.is_empty()) {
            cx.subst = std::rc::Rc::new(self.ctor_tparams(own, &cx, false));
        }
        let (extends, implemented) = self.heritage(id, &cx);
        let members = c
            .members
            .iter()
            .filter(|m| !(c.is_abstract && matches!(m, Member::Constructor(_))))
            .collect::<Vec<_>>();
        let mut out = Vec::new();
        for m in members {
            self.member(m, &c.members, &cx, &mut out);
        }
        let keyed = self.symbol_members(id, &c.js_name);
        for m in &keyed {
            self.member(m, &[], &cx, &mut out);
        }
        // What the class it extends has, it has by its prototype chain.
        let mut seen = HashSet::from([id]);
        let mut taken = Taken::default();
        taken.own(c.members.iter().chain(&keyed));
        for h in &implemented.inherited {
            self.inherits(h, &mut seen, &mut taken, 0);
        }
        let copy = Tcx {
            copied: true,
            ..cx.clone()
        };
        // A copy is read where the class's type parameters aren't.
        self.hides = tparams.iter().map(|p| p.name.clone()).collect();
        for h in &implemented.of {
            self.implement(h, &copy, &mut seen, &mut taken, &mut out, 0);
        }
        self.hides.clear();
        // A symbol's member takes its name after the members named it.
        out.sort_by_key(|o| {
            o.member
                .kind
                .name()
                .is_some_and(|n| n.starts_with("[Symbol."))
        });
        let implements = implemented.implements;
        symbol_keys(&mut out);
        // A class has a member of each property it implements, and one no
        // export reaches has no static for its instances to declare again.
        let mut held = taken.1;
        if self.type_only(id) {
            let own = out.iter().filter_map(|o| property(&o.member));
            held.extend(own.map(|(name, _)| name));
        }
        if !held.is_empty() {
            self.held.insert((place.clone(), ir.clone()), held);
        }
        // What its instances declare of a constant is settled once the
        // statics a namespace folds in are known, which may leave none.
        self.one_statics(&mut out, &place, &ir);
        lone_constants(&mut out.iter_mut().map(|o| &mut o.member).collect::<Vec<_>>());
        resolve_conflicts(&mut out, &mut self.diagnostics);
        let out = out.into_iter().map(|o| o.member).collect();
        abi::Class {
            assoc: Vec::new(),
            meta: self.decl_meta(id, doc, &c.js_name),
            kind: abi::ClassKind::Class,
            type_level: false,
            export: false,
            name: self.info[&id].name.clone(),
            tparams,
            extends,
            implements,
            members: out,
        }
    }

    /// The source's declaration a parent names, through its aliases: one of
    /// no declaration is itself. None where the source declares no such
    /// name.
    fn heritage_decl(&self, h: &Heritage) -> Option<TypeId> {
        let gctx = self.gctx;
        let (mut t, mut scope) = (&h.type_ref, h.scope);
        let mut alias = None;
        for _ in 0..16 {
            let TypeRef::Reference { segments, .. } = t else {
                break;
            };
            let found = self.named_id(segments, &Tcx::new(scope, &Place::default(), ""));
            let Some(id) = found else { break };
            match &gctx.get_type(id).kind {
                TypeKind::TypeAlias(a) => {
                    alias = Some(id);
                    (t, scope) = (&a.target, a.body_scope);
                }
                _ => return Some(id),
            }
        }
        alias
    }

    /// The source's declaration of a name as a heritage clause writes it.
    fn named_id(&self, segments: &[String], cx: &Tcx) -> Option<TypeId> {
        let id = match segments {
            // A class's `extends` holds a qualified name as one segment.
            [one] if one.contains('.') => {
                let segments: Vec<String> = one.split('.').map(String::from).collect();
                self.resolve_id(&segments, cx)
            }
            _ => self.resolve_id(segments, cx),
        };
        id.filter(|id| !self.builtin(*id))
    }

    /// The class or interface a parent names, with its inside as `cx`
    /// names it: its type parameters at the arguments it's named at,
    /// through the aliases it's named by.
    fn within(&mut self, h: &'a Heritage, cx: &Tcx) -> Option<(TypeId, Tcx)> {
        let gctx = self.gctx;
        let (mut t, mut cx) = (&h.type_ref, cx.at(h.scope));
        for _ in 0..16 {
            let TypeRef::Reference {
                segments,
                generic_args,
            } = t
            else {
                return None;
            };
            let id = self.named_id(segments, &cx)?;
            let (params, body, target) = match &gctx.get_type(id).kind {
                TypeKind::TypeAlias(a) => (&a.type_params, a.body_scope, Some(&a.target)),
                TypeKind::Interface(i) => (&i.type_params, i.body_scope, None),
                TypeKind::Class(c) => (&c.type_params, c.body_scope, None),
                _ => return None,
            };
            let mut subst = self.bind(params, generic_args, body, &cx, None);
            subst.retain(|name, _| params.iter().any(|p| p.name == *name));
            cx = Tcx {
                scope: body,
                subst: std::rc::Rc::new(subst),
                ..cx
            };
            match target {
                Some(target) => t = target,
                None => return Some((id, cx)),
            }
        }
        None
    }

    /// What a parent is in the IR: a class, an interface, or neither. A
    /// class no export reaches is an interface there (IR.md §5).
    fn parent_kind(&self, h: &Heritage) -> Option<abi::ClassKind> {
        let Some(id) = self.heritage_decl(h) else {
            // With no lib to declare it, a name is as its use declares it.
            let stubbed = match &h.type_ref {
                TypeRef::Reference { segments, .. } => self.stubs.get(&segments.join(".")),
                _ => None,
            };
            return (self.names_lib(h)).or(stubbed.map(|(kind, _)| *kind));
        };
        match &self.gctx.get_type(id).kind {
            TypeKind::Class(_) if self.type_only(id) => Some(abi::ClassKind::Interface),
            TypeKind::Class(_) => Some(abi::ClassKind::Class),
            TypeKind::Interface(_) => Some(abi::ClassKind::Interface),
            _ => None,
        }
    }

    /// Whether the class `id` is one of a module that no export reaches,
    /// which has no JS value.
    fn type_only(&self, id: TypeId) -> bool {
        let Some(info) = self.info.get(&id) else {
            return false;
        };
        let Some(spec) = &info.place.module else {
            return false;
        };
        // The module's item it is, or is in, under each of its names.
        let top = match (info.place.ns.first(), &self.gctx.get_type(id).kind) {
            (Some(ns), _) => vec![ns],
            (None, TypeKind::Class(c)) => vec![&info.name, &c.js_name],
            (None, _) => vec![&info.name],
        };
        let mut reached = self.reached.borrow_mut();
        let names = reached.entry(spec.clone()).or_insert_with(|| {
            let exports = self.exports(spec).unwrap_or_default();
            exports.into_iter().map(|e| e.name).collect()
        });
        !top.into_iter().any(|name| names.contains(name))
    }

    /// The parents of the class `id` (IR.md §4): the class it extends, the
    /// first of them that isn't an interface, else the first an interface
    /// of its extends, and the interfaces it implements, the rest. A
    /// second class is left out, as a class has one prototype chain. A
    /// class that is an interface in the IR extends them all.
    fn heritage(&mut self, id: TypeId, cx: &Tcx) -> (Vec<abi::TypeRef>, Implemented<'a>) {
        let gctx = self.gctx;
        let TypeKind::Class(c) = &gctx.get_type(id).kind else {
            return Default::default();
        };
        let mut parents = Vec::new();
        for h in &c.extends {
            // Its kind once it is lowered, which declares a lib's name.
            if let Some(r) = self.parent(&h.type_ref, &cx.at(h.scope)) {
                parents.push((h, r, self.parent_kind(h)));
            }
        }
        if self.type_only(id) {
            let mut extends = Vec::new();
            for (_, r, _) in parents {
                if !extends.contains(&r) {
                    extends.push(r);
                }
            }
            return (extends, Implemented::default());
        }
        let interface = Some(abi::ClassKind::Interface);
        let base = parents.iter().position(|(_, _, kind)| *kind != interface);
        let mut out = Implemented::default();
        let mut extends = None;
        for (n, (h, r, kind)) in parents.into_iter().enumerate() {
            if Some(n) == base {
                extends = Some(r);
                out.inherited.push(h);
            } else if kind != interface && extends.as_ref() == Some(&r) {
                // A merged interface names the class's parent again.
            } else if kind != interface {
                self.warn(format!(
                    "`{}` extends `{}` after another class: a class has one prototype chain, so it is left out",
                    c.js_name,
                    h.type_ref.format_ts()
                ));
            } else if !out.implements.contains(&r) {
                out.implements.push(r);
                out.of.push(h);
            }
        }
        if extends.is_none() {
            let mut seen = HashSet::new();
            let reached =
                (out.of.clone().into_iter()).find_map(|h| self.reached_class(h, cx, &mut seen, 0));
            if let Some((r, h)) = reached {
                extends = Some(r);
                out.inherited.push(h);
            }
        }
        (extends.into_iter().collect(), out)
    }

    /// The first class the interface `h` names extends, itself or by an
    /// interface it extends, as `cx` names it.
    fn reached_class(
        &mut self,
        h: &'a Heritage,
        cx: &Tcx,
        seen: &mut HashSet<TypeId>,
        depth: usize,
    ) -> Option<(abi::TypeRef, &'a Heritage)> {
        let gctx = self.gctx;
        let id = self.heritage_decl(h)?;
        if depth > 32 || !seen.insert(id) {
            return None;
        }
        let TypeKind::Interface(i) = &gctx.get_type(id).kind else {
            return None;
        };
        let (_, pcx) = self.within(h, cx)?;
        for parent in &i.extends {
            let found = match self.parent_kind(parent) {
                Some(abi::ClassKind::Interface) => {
                    self.reached_class(parent, &pcx, seen, depth + 1)
                }
                _ => (self.parent(&parent.type_ref, &pcx.at(parent.scope))).map(|r| (r, parent)),
            };
            if found.is_some() {
                return found;
            }
        }
        None
    }

    /// The class `h` names and what it has by its parents, as
    /// [`Self::heritage`] keeps them, into `seen`, and what it and the
    /// classes it extends declare themselves into `taken`.
    fn inherits(
        &self,
        h: &'a Heritage,
        seen: &mut HashSet<TypeId>,
        taken: &mut Taken,
        depth: usize,
    ) {
        let gctx = self.gctx;
        let Some(id) = self.heritage_decl(h) else {
            return;
        };
        if depth > 32 || !seen.insert(id) {
            return;
        }
        let TypeKind::Class(c) = &gctx.get_type(id).kind else {
            return;
        };
        taken.own(&c.members);
        taken.own(&self.symbol_members(id, &c.js_name));
        let mut base = false;
        for parent in &c.extends {
            if self.parent_kind(parent) == Some(abi::ClassKind::Interface) {
                self.implemented(parent, seen, depth + 1);
            } else if !std::mem::replace(&mut base, true) {
                self.inherits(parent, seen, taken, depth + 1);
            }
        }
    }

    /// The interface `h` names and all it extends, whose members its
    /// implementer has, into `seen`.
    fn implemented(&self, h: &'a Heritage, seen: &mut HashSet<TypeId>, depth: usize) {
        let gctx = self.gctx;
        let Some(id) = self.heritage_decl(h) else {
            return;
        };
        if depth > 32 || !seen.insert(id) {
            return;
        }
        let parents = match &gctx.get_type(id).kind {
            TypeKind::Class(c) => &c.extends,
            TypeKind::Interface(i) => &i.extends,
            _ => return,
        };
        for parent in parents {
            self.implemented(parent, seen, depth + 1);
        }
    }

    /// The members of the interface `h` names, and of what it extends, as
    /// those of the class that implements it (IR.md §4): read in the
    /// interface's scope at the arguments it's implemented at, and written
    /// where the class is. A declaration in `seen` has given its own, or
    /// the class has them by its prototype chain. A property in `taken`
    /// is the class's own, or a class's it extends, or an earlier
    /// interface's: one declaration gives all a name's overloads, and a
    /// read and a write of one property come from one each.
    fn implement(
        &mut self,
        h: &'a Heritage,
        cx: &Tcx,
        seen: &mut HashSet<TypeId>,
        taken: &mut Taken,
        out: &mut Vec<Overload>,
        depth: usize,
    ) {
        let gctx = self.gctx;
        let Some(id) = self.heritage_decl(h) else {
            return;
        };
        if depth > 32 || !seen.insert(id) {
            return;
        }
        let (js_name, members, parents) = match &gctx.get_type(id).kind {
            TypeKind::Interface(i) => (&i.js_name, &i.members, &i.extends),
            TypeKind::Class(c) => (&c.js_name, &c.members, &c.extends),
            _ => return,
        };
        let Some((_, pcx)) = self.within(h, cx) else {
            return;
        };
        let pcx = Tcx {
            owner: Some(js_name.clone()),
            ..pcx
        };
        let keyed = self.symbol_members(id, js_name);
        let mut named = Vec::new();
        let copied = out.len();
        for m in members.iter().chain(&keyed) {
            let Some(slot) = slot(m) else { continue };
            if !taken.has(&slot) {
                self.member(m, members, &pcx, out);
            }
            named.push(slot);
        }
        taken.1.extend(named.iter().map(|(name, _)| name.clone()));
        taken.0.extend(named);
        // A feature of the interface covers its members (IR.md §4), which
        // a copy is no longer one of.
        let features = Stated::of(&gctx.get_type(id).doc).features;
        for o in &mut out[copied..] {
            o.member.meta.attrs.feature = features.clone();
        }
        for parent in parents {
            self.implement(parent, &pcx, seen, taken, out, depth + 1);
        }
    }

    /// A copy's own type parameters under names apart from those its
    /// interface's arguments and its class are written with, which they
    /// would hide: `map<U>` on a class at its own `U` is `map<U2>`. None
    /// where none is renamed.
    fn apart(&self, own: &mut [abi::TypeParam], cx: &Tcx) -> Option<Tcx> {
        if !cx.copied || own.is_empty() {
            return None;
        }
        let mut names = HashSet::new();
        for t in cx.subst.values().chain(&cx.this) {
            t.walk(&mut |t| {
                if let abi::Type::Named(r) = t {
                    names.extend(r.path.segments.first().cloned());
                }
            });
        }
        let hidden: Vec<String> = (own.iter().map(|p| p.name.clone()))
            .filter(|n| names.contains(n))
            .collect();
        if hidden.is_empty() {
            return None;
        }
        names.extend(own.iter().map(|p| p.name.clone()));
        let mut subst = (*cx.subst).clone();
        let mut renamed = HashMap::new();
        for from in hidden {
            let to = names::unique(&from, |n| names.contains(n));
            names.insert(to.clone());
            subst.insert(from.clone(), abi::Type::named([to.as_str()]));
            renamed.insert(from, to);
        }
        for p in own.iter_mut() {
            if let Some(to) = renamed.get(&p.name) {
                p.name = to.clone();
            }
        }
        // A bound and a default name the callable's other parameters.
        let mut rename = |r: &mut abi::TypeRef| {
            if let ([name], abi::Base::Lexical) = (r.path.segments.as_slice(), &r.path.base) {
                if let Some(to) = renamed.get(name) {
                    r.path.segments = vec![to.clone()];
                }
            }
        };
        for p in own.iter_mut() {
            let bound = match &mut p.bound {
                Some(abi::Bound::Subtype(t) | abi::Bound::KeyOf(t)) => std::slice::from_mut(t),
                Some(abi::Bound::In(ts)) => ts.as_mut_slice(),
                None => &mut [],
            };
            for t in bound.iter_mut().chain(&mut p.default) {
                super::walk::ty(t, &mut rename);
            }
        }
        Some(Tcx {
            subst: std::rc::Rc::new(subst),
            ..cx.clone()
        })
    }

    /// A provided class: `export class`, its members exports (§17).
    pub(crate) fn export_class(&mut self, c: &ClassDecl, doc: Option<String>) -> abi::Class {
        let place = Place::default();
        if !c.type_params.is_empty() {
            self.warn(format!(
                "provides class {}: generic classes are not supported; its type parameters read as `Any`",
                c.name
            ));
        }
        let mut cx = Tcx::owned(c.body_scope, &place, &c.js_name, &c.name);
        cx.this = Some(abi::Type::named([c.name.as_str()]));
        cx.export = true;
        cx.subst = std::rc::Rc::new(
            c.type_params
                .iter()
                .map(|p| (p.name.clone(), abi::Type::Any))
                .collect(),
        );
        let extends: Vec<abi::TypeRef> = c
            .extends
            .first()
            .and_then(|h| self.parent(&h.type_ref, &cx.at(h.scope)))
            .into_iter()
            .collect();
        let mut out = Vec::new();
        for m in &c.members {
            self.member(m, &c.members, &cx, &mut out);
        }
        resolve_conflicts(&mut out, &mut self.diagnostics);
        let members: Vec<abi::Member> = out.into_iter().map(|o| o.member).collect();
        // An instance of a class with an imported base is constructed
        // through JS (`tw:new`), by a declared constructor. A base-less one
        // is constructed natively.
        if !extends.is_empty()
            && !members
                .iter()
                .any(|m| matches!(m.kind, abi::MemberKind::New(_)))
        {
            self.warn(format!(
                "provides class {}: no constructor, so the language can't construct one",
                c.name
            ));
        }
        abi::Class {
            assoc: Vec::new(),
            meta: abi::Meta {
                doc,
                ..Default::default()
            },
            kind: abi::ClassKind::Class,
            type_level: false,
            export: true,
            name: c.name.clone(),
            tparams: Vec::new(),
            extends,
            implements: Vec::new(),
            members,
        }
    }

    /// The symbol-keyed methods of the blocks that declare `id`, in
    /// declaration order.
    pub(crate) fn symbol_members(&self, id: TypeId, js_name: &str) -> Vec<Member> {
        let mut found: Vec<(ScopeId, &Member)> = self
            .gctx
            .scopes
            .symbol_members(js_name)
            .filter(|(s, _)| self.gctx.resolve_path(*s, js_name) == Some(id))
            .collect();
        found.sort_by_key(|(s, _)| s.0);
        found.into_iter().map(|(_, m)| m.clone()).collect()
    }

    pub(crate) fn interface(
        &mut self,
        id: TypeId,
        i: &InterfaceDecl,
        doc: Option<String>,
    ) -> abi::Class {
        let place = self.info[&id].place.clone();
        let ir = self.info[&id].name.clone();
        let tparams = self.tparams(
            &i.type_params,
            i.body_scope,
            &place,
            Some(&i.js_name),
            Some(&ir),
        );
        let mut cx = Tcx::owned(i.body_scope, &place, &i.js_name, &ir);
        cx.subst = self.defaults(&i.type_params, &cx);
        cx.this = self.this_type(id, &tparams, &place);
        let parents: Vec<(&Heritage, abi::TypeRef)> = i
            .extends
            .iter()
            .filter_map(|h| Some((h, self.parent(&h.type_ref, &cx.at(h.scope))?)))
            .collect();
        let instance = self.interface_instance(i, &parents);
        let extends = parents.into_iter().map(|(_, r)| r).collect();
        let mut out = Vec::new();
        for m in &i.members {
            self.member(m, &i.members, &cx, &mut out);
        }
        for m in self.symbol_members(id, &i.js_name) {
            self.member(&m, &[], &cx, &mut out);
        }
        if self.is_dictionary(id, 0) {
            let built = self.properties(id, &cx, 0).map(|fields| vec![fields]);
            out.splice(0..0, self.object_ctors(built, None, &cx));
        }
        symbol_keys(&mut out);
        resolve_conflicts(&mut out, &mut self.diagnostics);
        let out = out.into_iter().map(|o| o.member).collect();
        let mut meta = self.decl_meta(id, doc, &i.js_name);
        meta.attrs.js.extend(instance);
        abi::Class {
            assoc: Vec::new(),
            meta,
            kind: abi::ClassKind::Interface,
            type_level: false,
            export: false,
            name: self.info[&id].name.clone(),
            tparams,
            extends,
            implements: Vec::new(),
            members: out,
        }
    }

    /// The source's declaration a heritage clause names.
    fn heritage_id(&self, h: &Heritage) -> Option<TypeId> {
        let TypeRef::Reference { segments, .. } = &h.type_ref else {
            return None;
        };
        let cx = Tcx::new(h.scope, &Place::default(), "");
        let id = match segments.as_slice() {
            // A class's `extends` holds a qualified name as one segment.
            [one] if one.contains('.') => {
                let segments: Vec<String> = one.split('.').map(String::from).collect();
                self.resolve_id(&segments, &cx)
            }
            _ => self.resolve_id(segments, &cx),
        };
        id.filter(|id| !self.builtin(*id))
    }

    /// Whether an interface has an `instance` (IR.md §4): it declares a
    /// property of a literal type, or an interface it extends does, or it
    /// adds a required property to a class or an interface it extends.
    pub(crate) fn is_tested(&self, id: TypeId) -> bool {
        let i = match &self.gctx.get_type(id).kind {
            TypeKind::Interface(i) => i,
            TypeKind::DiscriminatedUnion(d) => return union_instance(d).is_some(),
            _ => return false,
        };
        // Asked once: every interface under one asks it of each it
        // extends, and they share those. One that reaches itself through
        // what it extends is asked as `false`.
        if let Some(known) = self.decided.borrow().get(&id) {
            return known.unwrap_or(false);
        }
        self.decided.borrow_mut().insert(id, None);
        let is = self.interface_test(i).is_some();
        self.decided.borrow_mut().insert(id, Some(is));
        is
    }

    /// What the `instance` of an interface is made of, `None` for one
    /// with none: [`Self::is_tested`] is whether it has one, and
    /// [`Self::interface_instance`] writes it.
    ///
    /// One that declares properties of literal types names the first
    /// parent a value can be tested as, a class or an interface with an
    /// `instance`, as it is an instance of that. Any other names the
    /// first interface with an `instance` alone, whose test its values
    /// pass, and no class: a class ahead of it in `extends` doesn't hide
    /// it.
    fn interface_test(&self, i: &InterfaceDecl) -> Option<InterfaceTest> {
        let literals = literal_props(i);
        let named = |class: bool| {
            i.extends.iter().position(|h| match self.heritage_id(h) {
                Some(id) => match &self.gctx.get_type(id).kind {
                    TypeKind::Class(_) => class,
                    TypeKind::Interface(_) => self.is_tested(id),
                    _ => false,
                },
                None => class && self.names_lib(h) == Some(abi::ClassKind::Class),
            })
        };
        if !literals.is_empty() {
            return Some(InterfaceTest {
                of: named(true),
                literals,
                added: Vec::new(),
            });
        }
        let of = named(false);
        let added = match self.extends_declared(i) {
            true => self.added_props(i),
            false => Vec::new(),
        };
        (of.is_some() || !added.is_empty()).then_some(InterfaceTest {
            of,
            literals,
            added,
        })
    }

    /// Whether the interface `i` extends a class or an interface, which
    /// the properties it adds tell it from: one the source declares, one
    /// of a `with` lib, or a standard error.
    fn extends_declared(&self, i: &InterfaceDecl) -> bool {
        i.extends.iter().any(|h| match self.heritage_id(h) {
            Some(id) => matches!(
                self.gctx.get_type(id).kind,
                TypeKind::Class(_) | TypeKind::Interface(_)
            ),
            None => self.names_lib(h).is_some(),
        })
    }

    /// The properties an interface adds that each of its values has, by
    /// which it's told from what it extends (IR.md §4): each required
    /// one, of no empty, that nothing it extends declares, by a name a
    /// test can write. The first four, as a test of literals reads.
    fn added_props(&self, i: &InterfaceDecl) -> Vec<String> {
        let (mut inherited, mut seen) = (HashSet::new(), HashSet::new());
        for h in &i.extends {
            self.declared_by(h, &mut seen, &mut inherited);
        }
        let mut added: Vec<String> = Vec::new();
        for m in &i.members {
            let Member::Getter(g) = m else { continue };
            let name = &g.js_name;
            if !g.optional
                && self.holds_value(&g.type_ref, g.scope, 0)
                && ts_gen_abi::text::is_ident(name)
                && !inherited.contains(name)
                && !added.contains(name)
            {
                added.push(name.clone());
            }
        }
        added.truncate(4);
        added
    }

    /// Whether a property of the type `t`, written in `scope`, holds a
    /// value in every object that has it: `t` admits neither `null` nor
    /// `undefined`, as written or through its aliases. `any`, `unknown`
    /// and a type parameter admit both, and so may a type that isn't
    /// evaluated, which is read as `any`: a conditional type, a `typeof`
    /// query.
    fn holds_value(&self, t: &TypeRef, scope: ScopeId, depth: usize) -> bool {
        match t {
            TypeRef::Null
            | TypeRef::Undefined
            | TypeRef::Void
            | TypeRef::Never
            | TypeRef::Any
            | TypeRef::Unknown => false,
            TypeRef::Union(u) => u
                .members()
                .iter()
                .all(|m| self.holds_value(m, scope, depth)),
            TypeRef::Intersection(ts) => ts.iter().all(|m| self.holds_value(m, scope, depth)),
            TypeRef::Reference { segments, .. } => {
                if let [name] = segments.as_slice() {
                    let binding = self.gctx.scopes.resolve_binding(scope, name);
                    if matches!(binding, Some(Binding::TypeParam)) {
                        return false;
                    }
                }
                let cx = Tcx::new(scope, &Place::default(), "");
                let id = self.resolve_id(segments, &cx);
                match id.map(|id| &self.gctx.get_type(id).kind) {
                    Some(TypeKind::TypeAlias(a)) => {
                        depth < 16 && self.holds_value(&a.target, a.body_scope, depth + 1)
                    }
                    _ => true,
                }
            }
            // What isn't evaluated reads as `any`.
            TypeRef::KeyOf(_)
            | TypeRef::IndexedAccess(..)
            | TypeRef::Mapped(_)
            | TypeRef::Unresolved(_) => false,
            TypeRef::Boolean
            | TypeRef::Number
            | TypeRef::String
            | TypeRef::BigInt
            | TypeRef::Object
            | TypeRef::Symbol
            | TypeRef::ArrayBufferView
            | TypeRef::PropertyKey
            | TypeRef::AbiScalar(_)
            | TypeRef::Array(_)
            | TypeRef::Tuple(_)
            | TypeRef::Function(_)
            | TypeRef::StringLiteral(_)
            | TypeRef::NumberLiteral(..)
            | TypeRef::BooleanLiteral(_)
            | TypeRef::Template { .. }
            | TypeRef::ObjectLiteral(_) => true,
        }
    }

    /// The JS names of the instance members the parent `h` names declares
    /// or inherits, into `out`. A declaration in `seen` has given its own.
    fn declared_by(&self, h: &Heritage, seen: &mut HashSet<TypeId>, out: &mut HashSet<String>) {
        let names = |members: &[Member], out: &mut HashSet<String>| {
            out.extend(members.iter().filter_map(|m| match m {
                Member::Getter(g) => Some(g.js_name.clone()),
                Member::Setter(s) => Some(s.js_name.clone()),
                Member::Method(m) => Some(m.js_name.clone()),
                _ => None,
            }))
        };
        let Some(id) = self.heritage_id(h) else {
            let TypeRef::Reference { segments, .. } = &h.type_ref else {
                return;
            };
            let name = segments.join(".");
            match self.lib_types.contains_key(&name) {
                true => lib_members(&self.opts.with, &name, 0, out),
                false if STANDARD_ERRORS.contains(&name.as_str()) => {
                    out.extend(ERROR_MEMBERS.iter().map(|m| m.to_string()))
                }
                false => {}
            }
            return;
        };
        if !seen.insert(id) {
            return;
        }
        match &self.gctx.get_type(id).kind {
            TypeKind::Class(c) => {
                names(&c.members, out);
                for parent in &c.extends {
                    self.declared_by(parent, seen, out);
                }
            }
            TypeKind::Interface(p) => {
                names(&p.members, out);
                for parent in &p.extends {
                    self.declared_by(parent, seen, out);
                }
            }
            _ => {}
        }
    }

    /// What a heritage clause the source doesn't declare names: a class
    /// or an interface of a `with` lib, or a standard error, which is a
    /// class with a JS value.
    fn names_lib(&self, h: &Heritage) -> Option<abi::ClassKind> {
        let TypeRef::Reference { segments, .. } = &h.type_ref else {
            return None;
        };
        let name = segments.join(".");
        match self.lib_types.get(&name) {
            Some((_, _, kind)) => *kind,
            None => STANDARD_ERRORS
                .contains(&name.as_str())
                .then_some(abi::ClassKind::Class),
        }
    }

    /// The class an interface with an `instance` is tested as, where the
    /// source declares it, with the properties its first alternative
    /// reads there.
    fn tested_as(
        &self,
        id: TypeId,
        depth: usize,
    ) -> Option<(&ClassDecl, Vec<(String, abi::Literal)>)> {
        match &self.gctx.get_type(id).kind {
            TypeKind::Class(c) => Some((c, Vec::new())),
            TypeKind::Interface(i) if depth < 16 => {
                // A test that names nothing it extends names no class: its
                // values aren't known for one's by it.
                let test = self.interface_test(i)?;
                let parent = self.heritage_id(&i.extends[test.of?])?;
                let (class, mut props) = self.tested_as(parent, depth + 1)?;
                for (name, literals) in test.literals {
                    props.push((name, literals.into_iter().next()?));
                }
                Some((class, props))
            }
            _ => None,
        }
    }

    /// The `args` an error arm's JS error is constructed with (IR.md
    /// §15), where the class it's tested as declares a constructor taking
    /// the message and, by name, a property the test reads:
    /// `new DOMException(message, "AbortError")`. Without them the class
    /// is constructed with the message alone.
    fn error_args(&self, class: &abi::Path, cx: &Tcx) -> Option<abi::JsEntry> {
        let (class, props) = self.tested_as(self.resolve_id(&class.segments, cx)?, 0)?;
        class.members.iter().find_map(|m| {
            let Member::Constructor(ctor) = m else {
                return None;
            };
            let mut args = Vec::new();
            let (mut message, mut read) = (false, false);
            for p in &ctor.params {
                let name = p.js_name.as_deref().unwrap_or(&p.name);
                match props.iter().find(|(k, _)| k == name) {
                    _ if p.variadic => return None,
                    _ if name == "message" && !message => {
                        message = true;
                        args.push(abi::Expr::name(abi::PAYLOAD));
                    }
                    Some((_, l)) => {
                        read = true;
                        args.push(abi::Expr::Lit(l.clone()));
                    }
                    None if p.optional => args.push(abi::Expr::Undefined),
                    None => return None,
                }
            }
            while args.last() == Some(&abi::Expr::Undefined) {
                args.pop();
            }
            (message && read).then_some(abi::JsEntry::Args(args))
        })
    }

    /// The `instance` of an interface that declares properties of literal
    /// types: the first parent a value can be tested as, a class or an
    /// interface with an `instance` of its own, and those properties. A
    /// property typed by several literals makes an alternative of each.
    ///
    /// ```ts
    /// interface AbortError extends DOMException {
    ///   readonly name: "AbortError";
    /// }
    /// ```
    ///
    /// is `@js(instance = DOMException[name = "AbortError"])`.
    ///
    /// One that declares none is told from what it extends, a class or
    /// an interface, by the properties it adds ([`Self::added_props`]),
    /// each tested for being there. The test names an interface it
    /// extends that has one, the first of them, and no class: what it
    /// extends is any object where that is an interface with no test.
    /// With nothing to add it is the test of that interface.
    ///
    /// ```ts
    /// interface R2ObjectBody extends R2Object {
    ///   readonly body: ReadableStream;
    /// }
    /// ```
    ///
    /// is `@js(instance = [body])`.
    fn interface_instance(
        &self,
        i: &InterfaceDecl,
        parents: &[(&Heritage, abi::TypeRef)],
    ) -> Option<abi::JsEntry> {
        let test = self.interface_test(i)?;
        let of = test.of.and_then(|n| {
            parents
                .iter()
                .find(|(h, _)| std::ptr::eq(*h, &i.extends[n]))
                .map(|(_, r)| r.path.clone())
        });
        let there = |name| (name, abi::Holds::There);
        let mut alts: Vec<Vec<(String, abi::Holds)>> =
            vec![test.added.into_iter().map(there).collect()];
        for (name, literals) in &test.literals {
            alts = alts
                .iter()
                .flat_map(|a| {
                    literals.iter().map(move |l| {
                        let mut a = a.clone();
                        a.push((name.clone(), abi::Holds::Lit(l.clone())));
                        a
                    })
                })
                .collect();
        }
        // The parent it names is one the IR can't.
        if of.is_none() && alts.iter().any(|props| props.is_empty()) {
            return None;
        }
        Some(abi::JsEntry::Instance(
            alts.into_iter()
                .map(|props| abi::InstancePred {
                    of: of.clone(),
                    props,
                })
                .collect(),
        ))
    }

    /// Whether an interface is a dictionary: properties alone, or an empty
    /// body over dictionary parents.
    fn is_dictionary(&self, id: TypeId, depth: usize) -> bool {
        let TypeKind::Interface(i) = &self.gctx.get_type(id).kind else {
            return false;
        };
        match i.classification {
            InterfaceClassification::Dictionary => !self.under_class_like(id, depth),
            _ if !i.members.is_empty() || i.extends.is_empty() || depth > 16 => false,
            _ => i.extends.iter().all(|h| {
                let cx = Tcx::new(h.scope, &Place::default(), "");
                self.parent_id(&h.type_ref, &cx)
                    .is_some_and(|p| self.is_dictionary(p, depth + 1))
            }),
        }
    }

    /// Whether a parent of an interface, however far up, is a class or a
    /// class-like interface: an object built of the interface's properties
    /// would lack that parent's methods.
    fn under_class_like(&self, id: TypeId, depth: usize) -> bool {
        let TypeKind::Interface(i) = &self.gctx.get_type(id).kind else {
            return false;
        };
        depth <= 16
            && i.extends.iter().any(|h| {
                let cx = Tcx::new(h.scope, &Place::default(), "");
                let parent = self.parent_id(&h.type_ref, &cx);
                parent.is_some_and(|p| match &self.gctx.get_type(p).kind {
                    TypeKind::Class(_) => true,
                    TypeKind::Interface(parent) => {
                        let plain = |m: &Member| {
                            matches!(
                                m,
                                Member::Getter(_) | Member::Setter(_) | Member::IndexSignature(_)
                            )
                        };
                        !parent.members.iter().all(plain) || self.under_class_like(p, depth + 1)
                    }
                    _ => false,
                })
            })
    }

    /// The declaration a parent names, through the aliases of it (`type
    /// BaseAlias = Base`).
    fn parent_id(&self, t: &TypeRef, cx: &Tcx) -> Option<TypeId> {
        let TypeRef::Reference { segments, .. } = t else {
            return None;
        };
        let id = self.resolve_id(segments, cx)?;
        match &self.gctx.get_type(id).kind {
            TypeKind::TypeAlias(a) if a.type_params.is_empty() && !cx.aliases.contains(&id) => {
                let mut aliases = (*cx.aliases).clone();
                aliases.push(id);
                let cx = Tcx {
                    aliases: std::rc::Rc::new(aliases),
                    ..cx.at(a.body_scope)
                };
                self.parent_id(&a.target, &cx)
            }
            _ => Some(id),
        }
    }

    /// A discriminated union reads as one dictionary over every branch's
    /// properties.
    pub(crate) fn discriminated_union(
        &mut self,
        id: TypeId,
        d: &DiscriminatedUnionDecl,
        doc: Option<String>,
    ) -> abi::Class {
        let place = self.info[&id].place.clone();
        let ir = self.info[&id].name.clone();
        let tparams = self.tparams(
            &d.type_params,
            d.body_scope,
            &place,
            Some(&d.js_name),
            Some(&ir),
        );
        let mut cx = Tcx::owned(d.body_scope, &place, &d.js_name, &ir);
        cx.this = self.this_type(id, &tparams, &place);
        let mut out = Vec::new();
        for m in &d.members {
            self.member(m, &d.members, &cx, &mut out);
        }
        let by = match d.discriminators.as_slice() {
            [by] => Ok(by.as_str()),
            _ => Err("more than one property tells its branches apart".to_string()),
        };
        let branches = by.clone().map(|_| {
            let branches = d.branches.iter();
            branches.map(|b| fields(b, &d.members, &cx)).collect()
        });
        out.splice(0..0, self.object_ctors(branches, by.ok(), &cx));
        resolve_conflicts(&mut out, &mut self.diagnostics);
        let out = out.into_iter().map(|o| o.member).collect();
        let mut meta = self.decl_meta(id, doc, &d.js_name);
        meta.attrs.js.extend(union_instance(d));
        abi::Class {
            assoc: Vec::new(),
            meta,
            kind: abi::ClassKind::Interface,
            type_level: false,
            export: false,
            name: self.info[&id].name.clone(),
            tparams,
            extends: Vec::new(),
            implements: Vec::new(),
            members: out,
        }
    }

    pub(crate) fn string_enum(
        &mut self,
        id: TypeId,
        e: &StringEnumDecl,
        doc: Option<String>,
    ) -> abi::Enum {
        let mut arms: Vec<abi::Arm> = Vec::new();
        let mut first: HashMap<&str, String> = HashMap::new();
        for v in &e.variants {
            let name = names::unique(&v.rust_name, |n| {
                arms.iter().any(|a| names::same(&a.name, n))
            });
            let (js, value) = match first.get(v.js_value.as_str()) {
                Some(other) => (Vec::new(), Some(abi::ArmValue::Alias(other.clone()))),
                None => {
                    first.insert(&v.js_value, name.clone());
                    let literal = abi::Literal::Str(v.js_value.clone());
                    (vec![abi::JsEntry::Literal(literal)], None)
                }
            };
            arms.push(abi::Arm {
                meta: abi::Meta {
                    doc: names::doc(&v.doc),
                    attrs: abi::Attrs {
                        js,
                        ..Default::default()
                    },
                    ..Default::default()
                },
                name,
                payload: Vec::new(),
                value,
            });
        }
        abi::Enum {
            meta: self.decl_meta(id, doc, &e.name),
            name: self.info[&id].name.clone(),
            carrier: None,
            extends: Vec::new(),
            arms,
            members: Vec::new(),
        }
    }

    pub(crate) fn numeric_enum(
        &mut self,
        id: TypeId,
        e: &NumericEnumDecl,
        doc: Option<String>,
    ) -> abi::Enum {
        let values: Vec<i64> = e.variants.iter().map(|v| v.value).collect();
        let carrier = int_carrier(&values);
        // A repeated value is an alias of the first arm with it.
        let mut first: HashMap<i64, &str> = HashMap::new();
        let arms = e
            .variants
            .iter()
            .map(|v| abi::Arm {
                meta: abi::Meta {
                    doc: names::doc(&v.doc),
                    ..Default::default()
                },
                name: v.js_name.clone(),
                payload: Vec::new(),
                value: Some(match first.get(&v.value) {
                    Some(name) => abi::ArmValue::Alias(name.to_string()),
                    None => {
                        first.insert(v.value, &v.js_name);
                        abi::ArmValue::Int(v.value)
                    }
                }),
            })
            .collect();
        abi::Enum {
            meta: self.decl_meta(id, doc, &e.name),
            name: self.info[&id].name.clone(),
            carrier: Some(carrier),
            extends: Vec::new(),
            arms,
            members: Vec::new(),
        }
    }

    /// Type parameters, less those the parse erased to a primitive. A
    /// subtype constraint on a class or interface is the bound.
    ///
    /// Notes the literal-only type parameters of the declaration `id`
    /// and of those inside it, by their bounds, ahead of any use.
    pub(crate) fn literal_params(&mut self, id: TypeId, place: &Place) {
        let (params, scope) = match &self.gctx.get_type(id).kind {
            TypeKind::Namespace(ns) => {
                let inner = place.child(&self.namespace_name(place, id, ns));
                for &child in &ns.declarations {
                    if self.in_lib(child, &inner) {
                        self.literal_params(child, &inner);
                    }
                }
                return;
            }
            TypeKind::Class(c) => (c.type_params.clone(), c.body_scope),
            TypeKind::Interface(i) => (i.type_params.clone(), i.body_scope),
            TypeKind::DiscriminatedUnion(d) => (d.type_params.clone(), d.body_scope),
            _ => return,
        };
        let Some(info) = self.info.get(&id).cloned() else {
            return;
        };
        let cx = Tcx::new(scope, &info.place, "");
        let kept: Vec<&TypeParam> = params.iter().filter(|p| !self.dropped(p, scope)).collect();
        // The declaration says what its bounds warn of.
        let said = self.diagnostics.len();
        for (k, p) in kept.into_iter().enumerate() {
            let Some(c) = p
                .constraint
                .as_ref()
                .filter(|c| self.spells_literals(c, &cx))
            else {
                continue;
            };
            let t = self.type_arg(c, true, &cx.anchored(&p.name));
            if self.literal_set(&t, &info.place).is_some() {
                let key = (info.place.clone(), info.name.clone(), k);
                self.lit_args.entry(key).or_insert_with(|| vec![t]);
            }
        }
        self.diagnostics.truncate(said);
    }

    /// Whether `t` is written as string literals alone: one, a union of
    /// them, or a set of them by name. Reading one lowers nothing else.
    fn spells_literals(&self, t: &TypeRef, cx: &Tcx) -> bool {
        match t {
            TypeRef::StringLiteral(_) => true,
            TypeRef::Union(u) => u.members().iter().all(|m| self.spells_literals(m, cx)),
            TypeRef::Reference {
                segments,
                generic_args,
            } if generic_args.is_empty() => self
                .resolve_id(segments, cx)
                .is_some_and(|id| matches!(self.gctx.get_type(id).kind, TypeKind::StringEnum(_))),
            _ => false,
        }
    }

    /// A parameter bounded by string literals stays generic, bounded `in`
    /// the sets of them it's instantiated at, its bound's first (#199).
    /// Config bounds (`Owner.Param`) replace the bound.
    fn tparams(
        &mut self,
        ps: &[TypeParam],
        scope: ScopeId,
        place: &Place,
        key: Option<&str>,
        decl: Option<&str>,
    ) -> Vec<abi::TypeParam> {
        let cx = Tcx::new(scope, place, key.unwrap_or_default());
        self.tparams_in(ps, &cx, key, decl)
    }

    /// [`Self::tparams`], each bound and default read in `cx`.
    fn tparams_in(
        &mut self,
        ps: &[TypeParam],
        cx: &Tcx,
        key: Option<&str>,
        decl: Option<&str>,
    ) -> Vec<abi::TypeParam> {
        let (scope, place) = (cx.scope, &cx.place);
        let kept: Vec<&TypeParam> = ps.iter().filter(|p| !self.dropped(p, scope)).collect();
        let mut out = Vec::new();
        for (k, p) in kept.into_iter().enumerate() {
            let bound = p.constraint.as_ref().and_then(|c| {
                let cx = cx.tparam(&p.name);
                match self.type_arg(c, true, &cx) {
                    t if self.literal_set(&t, place).is_some() => {
                        if let Some(ir) = decl {
                            let key = (place.clone(), ir.to_string(), k);
                            self.lit_args.entry(key).or_insert_with(|| vec![t.clone()]);
                        }
                        Some(abi::Bound::In(vec![t]))
                    }
                    t if self.is_unit_enum(&t, place) => Some(abi::Bound::In(vec![t])),
                    // A union's values aren't types to pick from.
                    t @ abi::Type::Named(_) if !self.is_enum(&t, place) => {
                        Some(abi::Bound::Subtype(t))
                    }
                    // `T extends unknown` is unbounded as written.
                    abi::Type::Any if is_top(c) => None,
                    t => {
                        let at = key.map_or_else(String::new, |k| format!("{k}."));
                        // A copy's bound is its interface's argument.
                        let copy = match (&cx.decl, cx.copied) {
                            (Some(class), true) => format!(
                                ", and on `{class}` it is `{}`",
                                ts_gen_abi::text::print_type(&t)
                            ),
                            _ => String::new(),
                        };
                        self.warn(format!(
                            "`{at}{} extends {}`: only a class, interface or enum bounds a type parameter{copy}, so it is unbounded",
                            p.name,
                            c.format_ts()
                        ));
                        None
                    }
                }
            });
            let configured = key.and_then(|js| {
                let key = format!("{js}.{}", p.name);
                let found = self.opts.bounds.iter().find(|(k, _)| *k == key);
                found.map(|(k, ts)| {
                    self.bounds_used.insert(k.clone());
                    ts.clone()
                })
            });
            let lit = decl
                .map(|ir| (place.clone(), ir.to_string(), k))
                .filter(|key| self.lit_args.contains_key(key));
            let default = p.default.as_ref().map(|d| {
                let t = self.type_arg(d, lit.is_some(), &cx.tparam(&p.name));
                // The default is an instantiation, whether or not a use
                // leaves the argument out.
                if let Some(key) = lit {
                    if self.literal_set(&t, place).is_some() && !self.in_bound(&key, &t) {
                        self.lit_args.entry(key).or_default().push(t.clone());
                    }
                }
                boxed(t)
            });
            out.push(abi::TypeParam {
                name: p.name.clone(),
                bound: match configured {
                    Some(ts) => Some(abi::Bound::In(ts)),
                    None => bound,
                },
                default,
            });
        }
        out
    }

    fn parent(&mut self, t: &TypeRef, cx: &Tcx) -> Option<abi::TypeRef> {
        // A class's `extends` holds a qualified name as one dotted segment.
        let path = match t {
            TypeRef::Reference {
                segments,
                generic_args,
            } if segments.len() == 1 && segments[0].contains('.') => Some(TypeRef::Reference {
                segments: segments[0].split('.').map(String::from).collect(),
                generic_args: generic_args.clone(),
            }),
            _ => None,
        };
        let t = path.as_ref().unwrap_or(t);
        // A union alias names an enum, or nothing the IR declares where it
        // has type parameters: no class or interface to extend.
        if let TypeRef::Reference {
            segments,
            generic_args,
        } = t
        {
            if self.union_alias(segments, generic_args, cx).is_some() {
                self.warn(format!(
                    "{}: its parent `{}` is a union, which nothing extends, so it is left out",
                    cx.location(),
                    t.format_ts()
                ));
                return None;
            }
        }
        match self.ty(t, cx) {
            abi::Type::Named(r) => Some(r),
            _ => None,
        }
    }

    /// Lower `m`, one of `siblings`. A setter with no doc of its own
    /// states what its property's getter does: a property's tags are on
    /// both.
    fn member(&mut self, m: &Member, siblings: &[Member], cx: &Tcx, out: &mut Vec<Overload>) {
        let stated = |name: &str, is_static: bool| {
            let getter = siblings.iter().find_map(|m| match m {
                Member::Getter(g) if !is_static && g.js_name == name => Some(&g.doc),
                Member::StaticGetter(g) if is_static && g.js_name == name => Some(&g.doc),
                _ => None,
            });
            getter.and_then(|doc| Stated::of(doc).onto(&None))
        };
        match m {
            Member::Getter(g) => out.extend(
                self.getter(
                    &g.js_name,
                    &g.type_ref,
                    g.optional,
                    &g.throws,
                    names::doc(&g.doc),
                    false,
                    &cx.at(g.scope),
                )
                .map(Overload::plain),
            ),
            Member::StaticGetter(g) => {
                let stated = !g.optional && !cx.export && matches!(g.throws, Throws::None);
                let constant = stated
                    .then(|| constant(&g.js_name, &g.type_ref, names::doc(&g.doc), true))
                    .flatten();
                out.extend(match constant {
                    Some(c) => {
                        let class = (cx.decl.clone()).zip(cx.owner.clone());
                        self.state(&cx.place, class, &g.js_name, &g.type_ref);
                        Some(Overload::plain(c))
                    }
                    None => self
                        .getter(
                            &g.js_name,
                            &g.type_ref,
                            g.optional,
                            &g.throws,
                            names::doc(&g.doc),
                            true,
                            &cx.at(g.scope),
                        )
                        .map(Overload::plain),
                })
            }
            Member::Setter(s) => out.extend(self.setter(
                &s.js_name,
                &s.type_ref,
                names::doc(&s.doc).or_else(|| stated(&s.js_name, false)),
                false,
                &cx.at(s.scope),
            )),
            Member::StaticSetter(s) => out.extend(self.setter(
                &s.js_name,
                &s.type_ref,
                names::doc(&s.doc).or_else(|| stated(&s.js_name, true)),
                true,
                &cx.at(s.scope),
            )),
            Member::Method(m) => {
                let cx = cx.at(m.body_scope).anchored(&m.js_name);
                let mut overloads = self.callable(
                    Form::Method(m.js_name.clone()),
                    false,
                    &m.type_params,
                    Sig {
                        params: &m.params,
                        scope: m.body_scope,
                    },
                    Some(&m.return_type),
                    &m.throws,
                    names::doc(&m.doc),
                    &cx,
                );
                if m.optional && !cx.export {
                    for o in &mut overloads {
                        o.member.meta.attrs.js.push(abi::JsEntry::Optional);
                    }
                }
                out.extend(overloads)
            }
            Member::StaticMethod(m) => {
                let cx = cx.at(m.body_scope).anchored(&m.js_name);
                out.extend(self.callable(
                    Form::Method(m.js_name.clone()),
                    true,
                    &m.type_params,
                    Sig {
                        params: &m.params,
                        scope: m.body_scope,
                    },
                    Some(&m.return_type),
                    &m.throws,
                    names::doc(&m.doc),
                    &cx,
                ))
            }
            Member::Constructor(c) => {
                let mut cx = cx.at(c.scope).anchored("new");
                // `new <T>(…): Slot<T>` constructs the class at its own
                // parameters, in order: they're the class's.
                let own = match (&c.result, &cx.this) {
                    (
                        Some(TypeRef::Reference {
                            segments,
                            generic_args,
                        }),
                        Some(abi::Type::Named(this)),
                    ) if cx
                        .owner
                        .as_ref()
                        .is_some_and(|o| segments == std::slice::from_ref(o))
                        && generic_args.len() == c.type_params.len()
                        && this.args.len() == c.type_params.len()
                        && generic_args
                            .iter()
                            .zip(&c.type_params)
                            .all(|(a, p)| *a == TypeRef::ident(&p.name)) =>
                    {
                        let mut subst = (*cx.subst).clone();
                        for (p, t) in c.type_params.iter().zip(&this.args) {
                            subst.insert(p.name.clone(), t.clone());
                        }
                        cx.subst = std::rc::Rc::new(subst);
                        &[][..]
                    }
                    _ => &c.type_params[..],
                };
                out.extend(self.callable(
                    Form::Ctor,
                    false,
                    own,
                    Sig {
                        params: &c.params,
                        scope: c.scope,
                    },
                    None,
                    &c.throws,
                    names::doc(&c.doc),
                    &cx,
                ))
            }
            Member::IndexSignature(i) => {
                let cx = cx.at(i.scope).anchored("at");
                let key = match self.ty(&i.key_type, &cx) {
                    abi::Type::Str => abi::Type::Str,
                    abi::Type::Scalar(abi::Scalar::F64) => abi::Type::Scalar(abi::Scalar::U32),
                    _ => {
                        let owner = cx.owner.as_deref().unwrap_or("<anonymous>");
                        let message = format!(
                            "`{owner}[{}]`: an index signature keyed by neither string nor number is not lowered",
                            i.key_type.format_ts()
                        );
                        self.unlowered(&cx, None, message);
                        return;
                    }
                };
                let (read, _) = self.result(&i.value_type, &cx, true);
                let write = (!i.readonly).then(|| self.inner(&i.value_type, &cx));
                out.extend(
                    index_members(key, read, write, i.is_static)
                        .into_iter()
                        .map(Overload::plain),
                );
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn getter(
        &mut self,
        js: &str,
        ty: &TypeRef,
        optional: bool,
        throws: &Throws,
        doc: Option<String>,
        is_static: bool,
        cx: &Tcx,
    ) -> Option<abi::Member> {
        let cx = cx.anchored(js);
        let (result, js_null) = self.result(ty, &cx, optional);
        let result = if js_null { with_null(result) } else { result };
        // `onmessage: never` is a property TS forbids.
        if result == abi::Type::Unit {
            let owner = cx.owner.as_ref().map_or(String::new(), |o| format!("{o}."));
            let message = format!(
                "`{owner}{js}: {}` holds no value, so it is not lowered",
                ty.format_ts()
            );
            self.unlowered(&cx, Some(js), message);
            return None;
        }
        let name = names::escape_member(js);
        let js_entries: Vec<abi::JsEntry> = names::rename(&name, js).into_iter().collect();
        Some(abi::Member {
            meta: abi::Meta {
                doc,
                attrs: abi::Attrs {
                    js: js_entries,
                    ..Default::default()
                },
                ..Default::default()
            },
            export: false,
            is_static,
            kind: abi::MemberKind::Get(name),
            tparams: Vec::new(),
            params: Vec::new(),
            result,
            throws: match throws {
                Throws::Type(t) => Some(self.throws_enum(t, &cx)),
                _ => None,
            },
        })
    }

    /// The arms a constructor fills the property `js` by: its type's, a
    /// list among them crossing as a `{@slice}` hint on the property
    /// states.
    fn written(
        &mut self,
        js: &str,
        ty: &TypeRef,
        hint: Option<SliceModeHint>,
        cx: &Tcx,
    ) -> Vec<Arm> {
        let arms = self.arms(ty, cx);
        let Some(hint) = hint.filter(|_| !cx.export) else {
            return arms;
        };
        // A property keeps its value past the call, so nothing lends it a
        // view.
        let hint = match hint {
            SliceModeHint::View { .. } => {
                let owner = cx.owner.as_ref().map_or(String::new(), |o| format!("{o}."));
                self.warn(format!(
                    "`{owner}{js}`: `{{@slice view}}` on a property reads as a copy, as the property retains its value"
                ));
                SliceModeHint::Copy
            }
            hint => hint,
        };
        let mut raw = Vec::new();
        self.arm_leaves(ty, cx, &mut raw);
        let listed: Vec<&abi::Type> = raw
            .iter()
            .filter_map(|(l, _)| match l {
                Leaf::Ty(abi::Type::Array(e)) => Some(&**e),
                _ => None,
            })
            .collect();
        hinted(arms, hint, &listed, &[])
    }

    /// A setter per value arm. `undefined` is expressed by not setting,
    /// and `null` is written. An export receives either absence from JS,
    /// so its value arms are plain `T?`.
    fn setter(
        &mut self,
        js: &str,
        ty: &TypeRef,
        doc: Option<String>,
        is_static: bool,
        cx: &Tcx,
    ) -> Vec<Overload> {
        let cx = cx.anchored(js).set();
        // A property is one field, its setter taking what its getter reads
        // (IR.md §6): a `{@slice}` hint states how a constructor fills it.
        let mut arms = self.arms(ty, &cx);
        if cx.export {
            arms = fold_absent(arms, true);
        } else {
            set_empties(&mut arms, self.opts.strict_nullable);
        }
        let mut out = Vec::new();
        for arm in arms {
            let mut v = Variant {
                params: Vec::new(),
                args: Vec::new(),
                shaped: false,
                slots: Vec::new(),
                lets: Vec::new(),
            };
            match arm {
                Arm::Value(t) => v.push_param("value", t, None),
                Arm::Const(lit) => v.push_const("value", lit),
                Arm::Undefined => continue,
            }
            out.push(build(
                &Form::Set(js.into()),
                is_static,
                v,
                Vec::new(),
                abi::Type::Unit,
                false,
                None,
                if out.is_empty() { doc.clone() } else { None },
            ));
        }
        // A property's getter has said so of the property.
        let owner = cx.declared();
        let said = |u: &super::Unlowered| u.owner == owner && u.name.as_deref() == Some(js);
        if out.is_empty() && !self.unlowered.iter().any(said) {
            let owner = cx.owner.as_ref().map_or(String::new(), |o| format!("{o}."));
            let message = format!(
                "`{owner}{js}`: a setter of `{}` takes no value, so it is not lowered",
                ty.format_ts()
            );
            self.unlowered(&cx, Some(js), message);
        }
        out
    }

    pub(crate) fn function(
        &mut self,
        f: &FunctionDecl,
        place: &Place,
        doc: Option<String>,
    ) -> Vec<Overload> {
        let mut out = Vec::new();
        let cx = Tcx::new(f.body_scope, place, &f.js_name);
        out.extend(self.callable(
            Form::Method(f.js_name.clone()),
            false,
            &f.type_params,
            Sig {
                params: &f.params,
                scope: f.body_scope,
            },
            Some(&f.return_type),
            &f.throws,
            doc,
            &cx,
        ));
        for o in &f.overloads {
            let cx = Tcx::new(o.body_scope, place, &f.js_name);
            out.extend(self.callable(
                Form::Method(f.js_name.clone()),
                false,
                &o.type_params,
                Sig {
                    params: &o.params,
                    scope: o.body_scope,
                },
                Some(&o.return_type),
                &o.throws,
                names::doc(&o.doc),
                &cx,
            ));
        }
        resolve_conflicts(&mut out, &mut self.diagnostics);
        out
    }

    /// A value is a live getter, and a setter unless it's `const` or a
    /// module's own binding, which only that module assigns.
    /// A `const` of one numeric literal is a constant, and an object of
    /// them a namespace of constants (IR.md §6).
    pub(crate) fn variable(
        &mut self,
        v: &VariableDecl,
        scope: ScopeId,
        place: &Place,
        doc: Option<String>,
        is_static: bool,
    ) -> Vec<Overload> {
        let cx = Tcx::new(scope, place, &v.js_name);
        if !v.constructs.is_empty() {
            match self.constructs(v, place, &doc) {
                Some(ctors) => {
                    for (target, o) in ctors {
                        self.folded.entry(target).or_default().push(o);
                    }
                    return Vec::new();
                }
                None => {
                    let message = format!(
                        "`{}`: construct signatures returning other than a class or interface are not lowered",
                        v.js_name
                    );
                    self.unlowered(&cx, Some(&v.js_name), message);
                }
            }
        }
        // A setter states what the variable does, without its doc.
        let stated = Stated::of(&doc).onto(&None);
        // A read annotated `@throws` is a getter's, as a static's is.
        let throws = !matches!(v.throws, Throws::None);
        if v.is_const && v.constructs.is_empty() && !throws {
            if let Some(c) = constant(&v.js_name, &v.type_ref, doc.clone(), is_static) {
                // A static's class is the one it folds into, which names it.
                self.state(place, None, &v.js_name, &v.type_ref);
                return vec![Overload::plain(c)];
            }
        }
        // A class has no namespace among its statics to hold them, and a
        // `typeof` query reads the object itself.
        let queried = self.gctx.scopes.is_queried(&v.js_name);
        if !is_static && !queried && !throws && self.constants_namespace(v, &doc, &cx) {
            return Vec::new();
        }
        for g in &v.constants {
            if let TypeRef::NumberLiteral(n, width) = &g.type_ref {
                let at = place.child(&v.js_name).written(&g.js_name);
                for tag in &width.0 {
                    self.stray_tag(*tag, *n, &format!("`{at}`"));
                }
            }
        }
        let mut out: Vec<Overload> = self
            .getter(
                &v.js_name,
                &v.type_ref,
                false,
                &v.throws,
                doc,
                is_static,
                &cx,
            )
            .map(Overload::plain)
            .into_iter()
            .collect();
        let binding = place.module.is_some() && place.ns.is_empty() && !is_static;
        if !v.is_const && !binding {
            out.extend(self.setter(&v.js_name, &v.type_ref, stated, is_static, &cx));
        }
        out
    }

    /// Lowers an object of constants as the namespace of its name would
    /// be: its constants there, or among the statics of the enum the name
    /// declares. False where one of its properties is no constant, or its
    /// name is one the IR escapes, which an export names as a value's.
    /// What `doc` states is a block's of that namespace.
    fn constants_namespace(&mut self, v: &VariableDecl, doc: &Option<String>, cx: &Tcx) -> bool {
        let members: Option<Vec<abi::Member>> = (v.constants.iter())
            .map(|g| constant(&g.js_name, &g.type_ref, names::doc(&g.doc), false))
            .collect();
        let named = names::escape_type(&v.js_name) == v.js_name;
        let Some(members) = members.filter(|ms| named && !ms.is_empty()) else {
            return false;
        };
        let place = &cx.place;
        // A namespace of its name holds them beside its own values, where
        // no name is a value twice.
        let inner = place.child(&v.js_name);
        let twice = |g: &crate::ir::StaticGetterMember| {
            let value = (inner.clone(), g.js_name.clone());
            self.namespace_values.contains(&value)
        };
        if v.constants.iter().any(twice) {
            return false;
        }
        // A value its module doesn't export is no value of the IR's.
        if let (Some(spec), []) = (&place.module, &place.ns[..]) {
            let exported = |e: &abi::ExportName| e.name == v.js_name;
            if !self.exports(spec).is_some_and(|es| es.iter().any(exported)) {
                return false;
            }
        }
        // The interface its type evaluates to is the value's alone, and
        // goes with it.
        if let TypeRef::Reference { segments, .. } = &v.type_ref {
            let evaluated = (self.resolve_id(segments, cx))
                .filter(|id| self.gctx.evaluated_type_ids.contains(id))
                .and_then(|id| self.info.get(&id));
            if let Some(info) = evaluated {
                let at = (info.place.module.clone(), info.place.child(&info.name).ns);
                self.made_up.insert(at);
            }
        }
        let folds = self.folds_into_class(place, &v.js_name);
        let class = names::escape_type(&v.js_name);
        for g in &v.constants {
            let class = (class.clone(), v.js_name.clone());
            match folds {
                true => self.state(place, Some(class), &g.js_name, &g.type_ref),
                false => self.state(&inner, None, &g.js_name, &g.type_ref),
            }
        }
        let stated = Stated::of(doc);
        if folds {
            let statics = members.into_iter().map(|mut m| {
                m.is_static = true;
                m.meta.attrs.feature = stated.features.clone();
                Overload::plain(m)
            });
            self.folded
                .entry((place.clone(), class))
                .or_default()
                .extend(statics);
        } else {
            self.namespaces
                .entry(inner.clone())
                .or_insert_with(|| v.js_name.clone());
            self.state_namespace(&inner, &stated);
            for m in members {
                self.push(&inner, abi::Decl::Member(m));
            }
        }
        true
    }

    /// A constructor-shaped value's construct signatures, as `@js(new = ...)`
    /// constructors of the classes and interfaces they return, by where
    /// those are declared (IR.md §6); `None` when one returns another type.
    fn constructs(
        &mut self,
        v: &VariableDecl,
        place: &Place,
        doc: &Option<String>,
    ) -> Option<Vec<((Place, String), Overload)>> {
        let mut out = Vec::new();
        for f in &v.constructs {
            let TypeRef::Reference {
                segments,
                generic_args,
            } = &f.return_type
            else {
                return None;
            };
            let id = self.resolve_id(segments, &Tcx::new(f.body_scope, place, &v.js_name))?;
            let decl = self.gctx.get_type(id);
            let (js, tps, tscope) = match &decl.kind {
                TypeKind::Class(c) => (c.js_name.clone(), c.type_params.clone(), c.body_scope),
                TypeKind::Interface(i) => (i.js_name.clone(), i.type_params.clone(), i.body_scope),
                _ => return None,
            };
            let info = self.info.get(&id)?;
            let (at, name) = (info.place.clone(), info.name.clone());
            let args: Vec<abi::Type> = tps
                .iter()
                .filter(|p| !self.dropped(p, tscope))
                .map(|p| abi::Type::named([p.name.as_str()]))
                .collect();
            let mut cx = Tcx::owned(f.body_scope, &at, &js, &name).anchored("new");
            // `new <T>(value: T): Stub<T>` constructs the type at its own
            // parameters, in order, as a class constructor does.
            let own = if generic_args.len() == f.type_params.len()
                && args.len() == f.type_params.len()
                && generic_args
                    .iter()
                    .zip(&f.type_params)
                    .all(|(a, p)| *a == TypeRef::ident(&p.name))
            {
                let mut subst = (*cx.subst).clone();
                for (p, t) in f.type_params.iter().zip(&args) {
                    subst.insert(p.name.clone(), t.clone());
                }
                cx.subst = std::rc::Rc::new(subst);
                &[][..]
            } else {
                &f.type_params[..]
            };
            cx.this = Some(abi::Type::Named(abi::TypeRef {
                path: self.path_to(&at, &name, &at),
                args,
            }));
            let base = match (&place.module, &at.module) {
                (a, b) if a == b => abi::Base::Lexical,
                (None, _) => abi::Base::Root,
                (Some(spec), _) => abi::Base::Module(spec.clone()),
            };
            let segments: Vec<String> = place
                .ns
                .iter()
                .cloned()
                .chain([v.js_name.clone()])
                .collect();
            if let Some(spec) = &place.module {
                self.new_values.insert((spec.clone(), segments[0].clone()));
            }
            let value = abi::JsEntry::New(abi::Path { base, segments });
            let said = self.unlowered.len();
            let ctors = self.callable(
                Form::Ctor,
                false,
                own,
                Sig {
                    params: &f.params,
                    scope: f.body_scope,
                },
                None,
                &f.throws,
                doc.clone(),
                &cx,
            );
            // The variable declares a construct signature, not its type.
            let declared = Location {
                module: place.module.clone(),
                path: place.ns.clone(),
            };
            for u in &mut self.unlowered[said..] {
                u.owner = declared.clone();
                u.name = Some(v.js_name.clone());
            }
            out.extend(ctors.into_iter().map(|mut o| {
                o.member.meta.attrs.js.push(value.clone());
                ((at.clone(), name.clone()), o)
            }));
        }
        Some(out)
    }

    /// The enum a written union of values (not only literals) is: the one
    /// a read of it is, a union `alias`'s where one names it. A union over
    /// a key is an overload per arm (IR.md §13), and so is a `{@slice
    /// view}` parameter's `buffer`, beside its view. An export's value
    /// comes from JS, so its union is an enum only when told apart.
    fn union_enum(
        &mut self,
        ty: &TypeRef,
        l: &Leaves,
        alias: Option<&TypeRef>,
        cx: &Tcx,
    ) -> Option<abi::Type> {
        let keyed = |t: &abi::Type| {
            let mut keyed = false;
            t.walk(&mut |t| {
                keyed |= match t {
                    abi::Type::Index(..) => true,
                    abi::Type::Named(r) => {
                        matches!(r.path.segments.as_slice(), [k] if self.keyed.contains(k))
                    }
                    _ => false,
                }
            });
            keyed
        };
        if l.values.iter().any(keyed) {
            return None;
        }
        let kinds = l.values.len()
            + usize::from(!l.strs.is_empty())
            + usize::from(!l.nums.is_empty())
            + usize::from(!l.bools.is_empty());
        if l.values.is_empty() || kinds < 2 {
            return None;
        }
        if cx.view && l.values.contains(&abi::Type::Buffer) {
            return None;
        }
        if cx.export && !self.discriminable(l, cx) {
            return None;
        }
        let t = match alias.and_then(|m| self.alias_ref(m, cx)) {
            Some((t, _)) => t,
            None => split_empties(self.join_type(ty, cx, Read::Inner).0).0,
        };
        (self.is_enum(&t, &cx.place) || self.is_lib_enum(&t, &cx.place)).then_some(t)
    }

    /// The arms of a written value: each value type, `null` as a constant,
    /// and literals as constants or one union.
    fn arms(&mut self, ty: &TypeRef, cx: &Tcx) -> Vec<Arm> {
        if let Some(t) = self.assoc_type(ty, cx) {
            let (null, undefined) = super::assoc::absent(ty);
            return whole(t, null, undefined, self.opts.strict_nullable);
        }
        let mut raw = Vec::new();
        self.arm_leaves(ty, cx, &mut raw);
        let raw: Vec<Leaf> = raw.into_iter().map(|(l, _)| l).collect();
        let mut l = Leaves::of(raw);
        // `any` holds `null` and `undefined` itself (IR.md §9).
        if l.top {
            return vec![Arm::Value(abi::Type::Any)];
        }
        // The alias a read names it by.
        let alias = self.alias_named(ty, cx).map(|(m, ..)| m);
        if let Some(value) = l.lone() {
            let value = self.alias_of_value(alias.as_ref(), value, cx);
            return whole(value, l.null, l.undefined, self.opts.strict_nullable);
        }
        // Literals of more than one kind are written as the one enum they
        // read as.
        if let Some(value) = self.literal_arms(&l, cx) {
            let value = self.alias_of_value(alias.as_ref(), value, cx);
            return whole(value, l.null, l.undefined, self.opts.strict_nullable);
        }
        if let Some(t) = self.union_enum(ty, &l, alias.as_ref(), cx) {
            return whole(t, l.null, l.undefined, self.opts.strict_nullable);
        }
        // An alias beside `null` names a union with a value arm only: its
        // literals stay the use's.
        let alias = alias.filter(|_| matches!(ty, TypeRef::Reference { .. }));
        let alias = alias.as_ref();
        let lit = |s: &String| abi::Type::Lit(abi::Literal::Str(s.clone()));
        let mut arms = Vec::new();
        // Number literals beside `number` are the set they read as: open,
        // or beside `string` and string literals, the whole union.
        if l.kept_nums && !l.open_nums {
            let (value, _) = self.join(l.value(), cx, Read::Inner);
            let value = self.alias_of_value(alias, value, cx);
            return whole(value, l.null, l.undefined, self.opts.strict_nullable);
        }
        if l.open_nums {
            let nums = std::mem::take(&mut l.nums);
            let mut set: Vec<abi::Type> = nums
                .iter()
                .map(|n| abi::Type::Lit(num_literal(*n)))
                .collect();
            set.push(abi::Type::ScalarBox(abi::Scalar::F64));
            let value = abi::Type::Union(set);
            arms.push(Arm::Value(
                match l.values.is_empty() && l.strs.is_empty() && l.bools.is_empty() {
                    true => self.alias_of_value(alias, value, cx),
                    false => value,
                },
            ));
        }
        if l.open {
            let strs = std::mem::take(&mut l.strs);
            let mut set: Vec<abi::Type> = strs.iter().map(lit).collect();
            set.push(abi::Type::StrBox);
            let value = abi::Type::Union(set);
            arms.push(Arm::Value(match l.values.is_empty() && l.nums.is_empty() {
                true => self.alias_of_value(alias, value, cx),
                false => value,
            }));
        }
        // String literals and sets of them alone are the one union they
        // read as: an alias's own, and a property's or a variable's.
        let sets = !l.open
            && !l.values.is_empty()
            && l.nums.is_empty()
            && l.bools.is_empty()
            && (l.values.iter()).all(|v| self.literal_set(v, &cx.place).is_some());
        if sets && alias.is_some() {
            let value = self.union(&l, cx);
            arms.push(Arm::Value(self.alias_of_value(alias, value, cx)));
            l.values.clear();
            l.strs.clear();
        }
        let merges = sets
            && matches!(cx.site, Site::Value | Site::Set)
            && (l.values.len() > 1 || !l.values.is_empty() && !l.strs.is_empty());
        if merges {
            let value = self.union(&l, cx);
            // Literals that one of its own sets holds merge nothing, and
            // stay beside it.
            if l.strs.is_empty() || !l.values.contains(&value) {
                arms.push(Arm::Value(value));
                l.values.clear();
                l.strs.clear();
            }
        }
        match l.strs.len() {
            0 => {}
            1 => arms.push(Arm::Const(abi::Literal::Str(l.strs[0].clone()))),
            _ => {
                let strs = std::mem::take(&mut l.strs);
                let value = abi::Type::Union(strs.iter().map(lit).collect());
                arms.push(Arm::Value(match l.values.is_empty() && l.nums.is_empty() {
                    true => self.alias_of_value(alias, value, cx),
                    false => value,
                }));
            }
        }
        match l.nums.as_slice() {
            [] => {}
            [n] if abi::is_safe_integer(*n) => arms.push(Arm::Const(abi::Literal::Int(*n as i64))),
            _ => {
                if !l.values.contains(&abi::Type::Scalar(abi::Scalar::F64)) {
                    l.values.push(abi::Type::Scalar(abi::Scalar::F64));
                }
            }
        }
        for b in &l.bools {
            arms.push(Arm::Const(abi::Literal::Bool(*b)));
        }
        let values: Vec<Arm> = l.values.into_iter().map(Arm::Value).collect();
        // Values first, so the plain arm keeps the plain name.
        let mut out = values;
        out.extend(arms);
        absent_arms(out, l.null, l.undefined, self.opts.strict_nullable)
    }

    /// Expand one signature into its IR overloads.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn callable(
        &mut self,
        form: Form,
        is_static: bool,
        tparams: &[TypeParam],
        sig: Sig<'_>,
        ret: Option<&TypeRef>,
        throws: &Throws,
        doc: Option<String>,
        cx: &Tcx,
    ) -> Vec<Overload> {
        let keyed = match form {
            Form::Method(_) => self.keyed_sig(&sig, ret, cx),
            _ => None,
        };
        let Some((params, kret, keys)) = keyed else {
            let none = Vec::new();
            return self.callable_as(form, is_static, tparams, sig, ret, throws, doc, cx, none);
        };
        self.keyed = keys.iter().map(|k| k.name.clone()).collect();
        let written = Sig {
            params: &params,
            scope: sig.scope,
        };
        let kret = kret.as_ref();
        let out = self.callable_as(
            form, is_static, tparams, written, kret, throws, doc, cx, keys,
        );
        self.keyed.clear();
        out
    }

    /// The signature as written where it is keyed (§13): its parameters
    /// and result before evaluation, and `K in keyof M` for each type
    /// parameter that types a parameter. `None` when it isn't keyed, or
    /// the IR can't state it.
    #[allow(clippy::type_complexity)]
    fn keyed_sig(
        &mut self,
        sig: &Sig<'_>,
        ret: Option<&TypeRef>,
        cx: &Tcx,
    ) -> Option<(Vec<Param>, Option<TypeRef>, Vec<abi::TypeParam>)> {
        if !self.opts.keyed || self.opts.lib.is_some() {
            return None;
        }
        let scopes = &self.gctx.scopes;
        let mut names: Vec<String> = Vec::new();
        let mut params = sig.params.to_vec();
        for (i, p) in params.iter_mut().enumerate() {
            if let Some(k) = scopes.key_param(sig.scope, i) {
                if !names.contains(k) {
                    names.push(k.clone());
                }
                p.type_ref = TypeRef::ident(k.clone());
            } else if let Some(t) = scopes.keyed(sig.scope, i) {
                p.type_ref = t.clone();
            }
        }
        if names.is_empty() {
            return None;
        }
        let ret = match scopes.keyed(sig.scope, usize::MAX) {
            Some(t) => Some(t.clone()),
            None => ret.cloned(),
        };
        let cx = cx.at(sig.scope);
        let mut keys = Vec::new();
        for k in &names {
            let (_, TypeRef::KeyOf(m)) = scopes.erased_bound(sig.scope, k)? else {
                return None;
            };
            if !self.is_map(m, &cx) {
                return None;
            }
            let m @ abi::Type::Named(_) = self.ty(m, &cx) else {
                return None;
            };
            keys.push(abi::TypeParam {
                name: k.clone(),
                bound: Some(abi::Bound::KeyOf(m)),
                default: None,
            });
        }
        self.keyed = names;
        let plain = params
            .iter()
            .map(|p| &p.type_ref)
            .chain(&ret)
            .all(|t| self.keyed_plain(t));
        self.keyed.clear();
        plain.then_some((params, ret, keys))
    }

    /// The IR has no constructor type parameters: they read as their
    /// default, else a class or interface they're bounded by, else `Any`.
    /// `cx`'s substitutions with those, which `note` warns of.
    fn ctor_tparams(
        &mut self,
        tparams: &[TypeParam],
        cx: &Tcx,
        note: bool,
    ) -> HashMap<String, abi::Type> {
        let any = abi::Type::Any;
        let mut subst = (*cx.subst).clone();
        for p in tparams {
            subst.insert(p.name.clone(), any.clone());
        }
        for p in tparams {
            let pcx = Tcx {
                subst: std::rc::Rc::new(subst.clone()),
                ..cx.clone()
            };
            let bound = p.constraint.as_ref().map(|c| self.ty(c, &pcx));
            let t = match (&p.default, bound) {
                (Some(d), _) => self.inner(d, &pcx),
                (None, Some(b @ abi::Type::Named(_))) if !self.is_enum(&b, &cx.place) => b,
                _ => any.clone(),
            };
            if note {
                self.warn(format!(
                    "{}: the constructor's own type parameter `{}` reads as `{}`",
                    cx.location(),
                    p.name,
                    print_type(&t)
                ));
            }
            subst.insert(p.name.clone(), t);
        }
        subst
    }

    /// [`Self::callable`], with `keys` among its type parameters.
    #[allow(clippy::too_many_arguments)]
    fn callable_as(
        &mut self,
        form: Form,
        is_static: bool,
        tparams: &[TypeParam],
        sig: Sig<'_>,
        ret: Option<&TypeRef>,
        throws: &Throws,
        doc: Option<String>,
        cx: &Tcx,
        keys: Vec<abi::TypeParam>,
    ) -> Vec<Overload> {
        let place = cx.place.clone();
        let hidden = self.hides.len();
        let (ctor_cx, apart);
        let (own_tparams, cx) = if matches!(form, Form::Ctor) && !tparams.is_empty() {
            let subst = self.ctor_tparams(tparams, cx, true);
            ctor_cx = Tcx {
                subst: std::rc::Rc::new(subst),
                ..cx.clone()
            };
            (Vec::new(), &ctor_cx)
        } else {
            let key = match (&cx.owner, &form) {
                (Some(o), Form::Method(n)) => format!("{o}.{n}"),
                (None, Form::Method(n)) => n.clone(),
                _ => String::new(),
            };
            // A type parameter that types the rest parameter is the rest's
            // tuple, which the IR reads as its array bound.
            let rest = rest_tparam(tparams, sig.params);
            // The callable's own type parameter hides an outer one of its
            // name.
            let hidden = tparams.iter().any(|p| cx.subst.contains_key(&p.name));
            let cx = if rest.is_some() || hidden {
                let mut subst = (*cx.subst).clone();
                for p in tparams {
                    subst.remove(&p.name);
                }
                if let Some(p) = rest {
                    let bound = p.constraint.as_ref().expect("an array bound");
                    let t = match self.ty(bound, cx) {
                        t @ abi::Type::Array(_) => t,
                        _ => abi::Type::Array(Box::new(abi::Type::Any)),
                    };
                    subst.insert(p.name.clone(), t);
                }
                ctor_cx = Tcx {
                    subst: std::rc::Rc::new(subst),
                    ..cx.clone()
                };
                &ctor_cx
            } else {
                cx
            };
            let kept: Vec<TypeParam> = tparams
                .iter()
                .filter(|p| rest.is_none_or(|r| r.name != p.name))
                .cloned()
                .collect();
            // A copy's bound and default are at its interface's arguments.
            let read = Tcx {
                this: cx.this.clone(),
                subst: cx.subst.clone(),
                decl: cx.decl.clone(),
                copied: cx.copied,
                holder: cx.holder.clone(),
                ..Tcx::new(sig.scope, &place, &key)
            };
            let mut own = self.tparams_in(&kept, &read, Some(&key), None);
            own.extend(keys);
            apart = self.apart(&mut own, cx);
            // A name a parameter is renamed to is none the copy reads.
            if apart.is_some() {
                let renamed = own.iter().map(|p| &p.name);
                let renamed = renamed.filter(|n| !kept.iter().any(|p| p.name == **n));
                self.hides.extend(renamed.cloned());
            }
            (own, apart.as_ref().unwrap_or(cx))
        };
        let (mut result, js_null) = match ret {
            Some(TypeRef::Never) => (abi::Type::Never, false),
            Some(r) => self.result(r, &cx.returned(), false),
            None => (abi::Type::Unit, false),
        };
        let specific = match throws {
            Throws::Type(t) => Some(self.throws_enum(t, cx)),
            _ => None,
        };
        // A `never` return always throws, whatever `@throws` says. A
        // promise's `@throws` names its rejections: a call that returns
        // one fails by rejecting it.
        let throws = match (throws, &mut result) {
            _ if matches!(ret, Some(TypeRef::Never)) => {
                Some(specific.unwrap_or_else(abi::Path::err))
            }
            (_, abi::Type::Future(_, e)) => {
                match (specific, throws) {
                    (Some(s), _) => *e = s,
                    (None, Throws::Never) => *e = abi::Path::never(),
                    _ => {}
                }
                None
            }
            (Throws::Never, _) => None,
            _ => Some(specific.unwrap_or_else(abi::Path::err)),
        };
        let js_name = match &form {
            Form::Method(n) | Form::Set(n) => n.as_str(),
            Form::Ctor => "constructor",
        };
        let once = self.once_params(cx.owner.as_deref(), js_name);
        let cancel = match result {
            abi::Type::Future(..) => self.cancel_param(&sig, cx),
            _ => None,
        };
        let variants = self.expand(&sig, js_name, cx);
        self.hides.truncate(hidden);
        variants
            .into_iter()
            .map(|mut v| {
                for p in &mut v.params {
                    p.once = once.contains(&p.name) && self.is_callback(&p.ty, &cx.place);
                }
                let mut lets = std::mem::take(&mut v.lets);
                if let Some(cancel) = &cancel {
                    lets.extend(cancellable(&mut v, cancel));
                }
                let mut o = build(
                    &form,
                    is_static,
                    v,
                    own_tparams.clone(),
                    result.clone(),
                    js_null,
                    throws.clone(),
                    doc.clone(),
                );
                o.member.meta.attrs.js.extend(lets);
                o
            })
            .collect()
    }

    /// The parameters config marks `@once` on `owner.member` (JS names).
    fn once_params(&self, owner: Option<&str>, member: &str) -> Vec<String> {
        let path = match owner {
            Some(o) => format!("{o}.{member}."),
            None => format!("{member}."),
        };
        self.opts
            .once
            .iter()
            .filter_map(|spec| spec.strip_prefix(&path))
            .filter(|p| !p.contains('.'))
            .map(str::to_string)
            .collect()
    }

    /// The named throws enum of `@throws {T}`, so a typed member never
    /// reads as bare `throws` (IR.md §15). Its classes are the arms, a
    /// subclass before its parents, shared by every use of the same set.
    /// It extends `err` unless it names `TypeError` or `RangeError`, which
    /// `err` folds into one arm: then it's an arm per class and its own
    /// `@fallback Error(Str)`.
    fn throws_enum(&mut self, t: &TypeRef, cx: &Tcx) -> abi::Path {
        let builtin = |t: &TypeRef| match t {
            TypeRef::Reference { segments, .. } => match segments.last().map(String::as_str) {
                Some(n @ ("Error" | "TypeError" | "RangeError")) => Some(n.to_string()),
                _ => None,
            },
            _ => None,
        };
        let members = match t {
            TypeRef::Union(u) => u.members().to_vec(),
            t => vec![t.clone()],
        };
        // A builtin isn't read, which would stub it: `@js` names the global.
        let mut classes: Vec<abi::Path> = Vec::new();
        let mut raw = Vec::new();
        for m in &members {
            match builtin(m) {
                Some(n) => classes.push(abi::Path::new([n.as_str()])),
                None => self.leaves(m, cx, &mut raw),
            }
        }
        for (leaf, _) in raw {
            if let Leaf::Ty(abi::Type::Named(r)) = leaf {
                if !classes.contains(&r.path) {
                    classes.push(r.path);
                }
            }
        }
        classes.dedup();
        let is = |c: &abi::Path, n: &str| c.segments.len() == 1 && c.segments[0] == n;
        let own = classes
            .iter()
            .any(|c| is(c, "TypeError") || is(c, "RangeError"));
        let mut arms: Vec<abi::Path> = classes
            .iter()
            .filter(|c| !is(c, "Error"))
            .cloned()
            .collect();
        self.subclasses_first(&mut arms, cx);
        let mut printed: Vec<String> = arms.iter().map(|c| c.segments.join(".")).collect();
        printed.sort();
        let key = format!("throws:{:?}:{printed:?}:{own}", cx.place);
        if let Some(abi::Type::Named(r)) = self.synth_ref(&key, &cx.place) {
            return r.path;
        }
        let stems: Vec<String> = arms
            .iter()
            .map(|c| {
                let last = c.segments.last().unwrap();
                names::pascal(last.strip_suffix("Error").unwrap_or(last))
            })
            .collect();
        // `@throws {Error}` alone is `ErrorErr`, still apart from untyped.
        let name = match stems.is_empty() {
            false => format!("{}Err", stems.join("Or")),
            true => "ErrorErr".to_string(),
        };
        let mut out: Vec<abi::Arm> = Vec::new();
        for c in arms {
            let base = names::lone(c.segments.last().unwrap());
            let arm = names::unique(&base, |n| {
                (!own && names::same(n, "TypeError"))
                    || names::same(n, "Error")
                    || out.iter().any(|a| names::same(&a.name, n))
            });
            let args = self.error_args(&c, cx);
            let instance = abi::JsEntry::Instance(vec![abi::InstancePred {
                of: Some(c),
                props: Vec::new(),
            }]);
            out.push(abi::Arm {
                meta: abi::Meta {
                    attrs: abi::Attrs {
                        js: std::iter::once(instance).chain(args).collect(),
                        ..Default::default()
                    },
                    ..Default::default()
                },
                name: arm,
                payload: vec![abi::Type::StrBox],
                value: None,
            });
        }
        let extends = match own {
            true => {
                out.push(abi::Arm {
                    meta: abi::Meta {
                        attrs: abi::Attrs {
                            fallback: true,
                            ..Default::default()
                        },
                        ..Default::default()
                    },
                    name: "Error".into(),
                    payload: vec![abi::Type::StrBox],
                    value: None,
                });
                Vec::new()
            }
            false => vec![abi::Path::err()],
        };
        match self.declare_enum(key, &name, out, extends, cx) {
            abi::Type::Named(r) => r.path,
            _ => abi::Path::err(),
        }
    }

    /// Order error classes so each comes before any class it extends: a
    /// subclass's arm must be tested first.
    fn subclasses_first(&self, classes: &mut Vec<abi::Path>, cx: &Tcx) {
        let mut out: Vec<abi::Path> = Vec::new();
        for c in std::mem::take(classes) {
            let at = out
                .iter()
                .position(|o| self.extends_class(&c, o, cx))
                .unwrap_or(out.len());
            out.insert(at, c);
        }
        *classes = out;
    }

    /// Whether `sub` extends `sup`, through the TS declarations: a class
    /// its parent, an interface each of its.
    fn extends_class(&self, sub: &abi::Path, sup: &abi::Path, cx: &Tcx) -> bool {
        self.resolve_id(&sub.segments, cx)
            .is_some_and(|id| self.extends_named(id, sup, 0))
    }

    fn extends_named(&self, id: TypeId, sup: &abi::Path, depth: usize) -> bool {
        let parents: Vec<&Heritage> = match &self.gctx.get_type(id).kind {
            TypeKind::Class(c) => c.extends.iter().collect(),
            TypeKind::Interface(i) => i.extends.iter().collect(),
            _ => return false,
        };
        depth < 32
            && parents.into_iter().any(|h| {
                let TypeRef::Reference { segments, .. } = &h.type_ref else {
                    return false;
                };
                segments.last() == sup.segments.last()
                    || self
                        .heritage_id(h)
                        .is_some_and(|p| self.extends_named(p, sup, depth + 1))
            })
    }

    /// The parameter whose dictionary takes an `AbortSignal` as `signal`,
    /// with the paths of `AbortController` and `AbortSignal`, when both
    /// are declared: a dropped future then aborts the call (IR.md §16).
    /// None where another parameter carries a signal and the call can't
    /// be passed what the two make.
    fn cancel_param(&mut self, sig: &Sig<'_>, cx: &Tcx) -> Option<Cancel> {
        if !self.opts.cancel || !self.declares_controller(cx) {
            return None;
        }
        if !self.declares_join(cx) {
            if self.signal_param(sig, cx).is_some() {
                self.warn(
                    "`AbortSignal.any` isn't declared, so no member is cancellable: a cancel signal joins the caller's through it",
                );
            }
            return None;
        }
        let path = |l: &mut Self, name: &str| {
            let r = TypeRef::Reference {
                segments: vec![name.into()],
                generic_args: Vec::new(),
            };
            match l.ty(&r, cx) {
                abi::Type::Named(r) => Some(r.path),
                _ => None,
            }
        };
        let controller = path(self, "AbortController")?;
        let signal = path(self, "AbortSignal")?;
        let (index, param, ty, id) = self.signal_param(sig, cx)?;
        // The call may follow a signal another parameter carries, which
        // a fill of the dictionary's would replace.
        let carrier = match self.carriers(sig, index, cx).as_slice() {
            [] => None,
            [(at, class)] => Some(self.made_of(sig, *at, class, index, id, cx)?),
            _ => return None,
        };
        // The bridge makes the empty object: a dictionary requiring nothing.
        let required = self.properties(id, cx, 0);
        let empty = required.map_or(true, |fields| fields.iter().all(|f| f.get.optional));
        let dictionary = match (self.is_dictionary(id, 0) && empty, self.ty(&ty, cx)) {
            (true, abi::Type::Named(r)) => Some(r.path),
            _ => None,
        };
        Some(Cancel {
            param,
            index,
            dictionary,
            carrier,
            controller,
            signal,
        })
    }

    /// The parameters that can carry a signal of their own, the
    /// dictionary's at `index` aside: each with the declaration that has
    /// it.
    fn carriers(&self, sig: &Sig<'_>, index: usize, cx: &Tcx) -> Vec<(usize, Signalled)> {
        let carried = |(at, p): (usize, &Param)| {
            let class = self.signalled(&p.type_ref, sig.scope, cx, 0)?;
            (at != index).then_some((at, class))
        };
        sig.params.iter().enumerate().filter_map(carried).collect()
    }

    /// The class or interface with an `AbortSignal` `signal` that `t` is
    /// or includes, through aliases and a union's arms.
    fn signalled(&self, t: &TypeRef, scope: ScopeId, cx: &Tcx, depth: usize) -> Option<Signalled> {
        match t {
            TypeRef::Union(u) => {
                (u.values().iter()).find_map(|m| self.signalled(m, scope, cx, depth))
            }
            TypeRef::Reference { segments, .. } => {
                let id = self.resolve_id(segments, &cx.at(scope))?;
                let members = match &self.gctx.get_type(id).kind {
                    TypeKind::TypeAlias(a) if depth < 32 => {
                        return self.signalled(&a.target, a.body_scope, cx, depth + 1);
                    }
                    TypeKind::Class(c) => &c.members,
                    TypeKind::Interface(i) => &i.members,
                    _ => return None,
                };
                has_signal(members).then(|| Signalled {
                    id,
                    segments: segments.clone(),
                    scope,
                })
            }
            _ => None,
        }
    }

    /// What a parameter typed `t` takes at runtime, as TypeScript writes
    /// it: `t` without its `null` and `undefined`, and without the type
    /// arguments of the input's declarations, which no value has.
    fn runtime_type(&self, t: &TypeRef, scope: ScopeId, cx: &Tcx) -> String {
        fn erased(l: &Lowerer<'_>, t: &TypeRef, cx: &Tcx) -> TypeRef {
            match t {
                TypeRef::Reference { segments, .. }
                    if l.resolve_id(segments, cx).is_some_and(|id| !l.builtin(id)) =>
                {
                    TypeRef::Reference {
                        segments: segments.clone(),
                        generic_args: Vec::new(),
                    }
                }
                TypeRef::Union(u) => TypeRef::union(u.members().iter().map(|m| erased(l, m, cx))),
                t => t.clone(),
            }
        }
        erased(self, &strip_empties(t), &cx.at(scope)).format_ts()
    }

    /// The carrier at `at` as the object the call is passed in its place:
    /// what its `class` makes of it and of the dictionary `id` at `index`,
    /// the parameter after it, where a constructor takes the two as the
    /// call does and the first alone. `fetch(input, init)` is
    /// `fetch(new Request(input, init))`.
    fn made_of(
        &mut self,
        sig: &Sig<'_>,
        at: usize,
        class: &Signalled,
        index: usize,
        id: TypeId,
        cx: &Tcx,
    ) -> Option<Carrier> {
        if at + 1 != index {
            return None;
        }
        let TypeKind::Class(c) = &self.gctx.get_type(class.id).kind else {
            return None;
        };
        let input = self.runtime_type(&sig.params[at].type_ref, sig.scope, cx);
        let ctors = c.members.iter().filter_map(|m| match m {
            Member::Constructor(k) if !c.is_abstract => Some(k),
            _ => None,
        });
        let takes = |k: &ConstructorMember, n: usize| {
            k.params.len() == n
                && k.params.iter().all(|p| !p.variadic)
                && self.runtime_type(&k.params[0].type_ref, k.scope, cx) == input
        };
        let dictionary = |k: &ConstructorMember| match strip_empties(&k.params[1].type_ref) {
            TypeRef::Reference { segments, .. } => self.resolve_id(&segments, &cx.at(k.scope)),
            _ => None,
        };
        let both = ctors
            .clone()
            .find(|k| takes(k, 2) && dictionary(k) == Some(id))?;
        if !both.params[1].optional && !ctors.clone().any(|k| takes(k, 1)) {
            return None;
        }
        let reference = TypeRef::Reference {
            segments: class.segments.clone(),
            generic_args: Vec::new(),
        };
        let abi::Type::Named(class) = self.ty(&reference, &cx.at(class.scope)) else {
            return None;
        };
        let param = self.param_names(sig.params, cx).swap_remove(at);
        Some(Carrier {
            param,
            class: class.path,
        })
    }

    /// The first parameter typed as an interface with an `AbortSignal`
    /// `signal`: its position, name, type and declaration.
    fn signal_param(
        &mut self,
        sig: &Sig<'_>,
        cx: &Tcx,
    ) -> Option<(usize, String, TypeRef, TypeId)> {
        let names = self.param_names(sig.params, cx);
        for (index, (p, name)) in sig.params.iter().zip(names).enumerate() {
            let ty = p
                .type_ref
                .split_empties()
                .map_or_else(|| p.type_ref.clone(), |(t, _)| t);
            let TypeRef::Reference { segments, .. } = &ty else {
                continue;
            };
            let Some(id) = self.resolve_id(segments, &cx.at(sig.scope)) else {
                continue;
            };
            let TypeKind::Interface(i) = &self.gctx.get_type(id).kind else {
                continue;
            };
            if has_signal(&i.members) {
                return Some((index, name, ty, id));
            }
        }
        None
    }

    /// Whether the input declares the `AbortController` cancellation
    /// calls: its constructor, `signal` and `abort`.
    fn declares_controller(&self, cx: &Tcx) -> bool {
        let Some(id) = self.resolve_id(&["AbortController".to_string()], cx) else {
            return false;
        };
        let TypeKind::Class(c) = &self.gctx.get_type(id).kind else {
            return false;
        };
        let has = |f: &dyn Fn(&Member) -> bool| c.members.iter().any(f);
        has(&|m| matches!(m, Member::Constructor(k) if k.params.is_empty()))
            && has(&|m| matches!(m, Member::Getter(g) if g.js_name == "signal"))
            && has(&|m| matches!(m, Member::Method(f) if f.js_name == "abort"))
    }

    /// Whether the input declares the `AbortSignal.any` that joins the
    /// controller's signal with the caller's.
    fn declares_join(&self, cx: &Tcx) -> bool {
        let Some(id) = self.resolve_id(&["AbortSignal".to_string()], cx) else {
            return false;
        };
        let TypeKind::Class(s) = &self.gctx.get_type(id).kind else {
            return false;
        };
        s.members
            .iter()
            .any(|m| matches!(m, Member::StaticMethod(f) if f.js_name == "any"))
    }

    /// Parameter names as TypeScript spells them, which generators make
    /// their own. Only a repeat, which the IR can't hold, is renamed.
    fn param_names(&mut self, params: &[Param], cx: &Tcx) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        for p in params {
            let name = p.js_name.clone().unwrap_or_else(|| p.name.clone());
            let unique = names::unique(&name, |n| out.contains(&n.to_string()));
            if unique != name {
                self.warn(format!(
                    "{}: parameter `{name}` repeats an earlier one's name, so it's `{unique}`",
                    cx.location()
                ));
            }
            out.push(unique);
        }
        out
    }

    /// The variants of `js_name`'s signature `sig`: none when a parameter
    /// is `never`.
    fn expand(&mut self, sig: &Sig<'_>, js_name: &str, cx: &Tcx) -> Vec<Variant> {
        let params = sig.params;
        let (fixed, rest) = match params.split_last() {
            Some((last, init)) if last.variadic => (init, Some(last)),
            _ => (params, None),
        };
        let pnames = self.param_names(params, cx);
        let tags: Vec<Option<String>> = params.iter().map(|p| type_arg_tag(&p.type_ref)).collect();
        let fills: Vec<LiteralFields> = params
            .iter()
            .map(|p| match cx.export {
                true => Default::default(),
                false => self.literal_fields(&p.type_ref, &cx.at(sig.scope)),
            })
            .collect();
        let made: Vec<Option<abi::Path>> = params
            .iter()
            .zip(&fills)
            .map(|(p, f)| self.constant_dictionary(&p.type_ref, &f.1, &cx.at(sig.scope)))
            .collect();
        let unshared: Vec<bool> = params.iter().map(|p| rejects_shared(&p.type_ref)).collect();
        let mut never = None;
        let arms: Vec<(Vec<Arm>, bool)> = fixed
            .iter()
            .enumerate()
            .map(|(i, p)| {
                let pcx = Tcx {
                    view: !cx.export && matches!(p.slice_mode, Some(SliceModeHint::View { .. })),
                    ..cx.param(&p.name, p.js_name.as_ref().unwrap_or(&p.name))
                };
                // A literal the call fills isn't the caller's to give.
                let filled = (!fills[i].0.is_empty()).then(|| open_args(&p.type_ref, &fills[i].0));
                let ty = filled.as_ref().unwrap_or(&p.type_ref);
                let mut raw = Vec::new();
                self.arm_leaves(ty, &pcx, &mut raw);
                if raw.is_empty() {
                    never.get_or_insert(i);
                }
                let mut arms = self.arms(ty, &pcx);
                // An export receives JS `null` as its own absence.
                if cx.export {
                    arms = fold_absent(arms, false);
                } else if let Some(hint) = p.slice_mode {
                    let listed: Vec<&abi::Type> = raw
                        .iter()
                        .filter_map(|(l, _)| match l {
                            Leaf::Ty(abi::Type::Array(e)) => Some(&**e),
                            _ => None,
                        })
                        .collect();
                    let values: Vec<abi::Type> = (raw.iter())
                        .filter_map(|(l, _)| match l {
                            Leaf::Ty(t) => Some(t.clone()),
                            _ => None,
                        })
                        .collect();
                    let copies = pair_typed_arrays(values.clone());
                    let copies = copies.into_iter().filter(|c| !values.contains(c));
                    // An `ArrayBufferView` in an enum is lent as one alone is.
                    let views = values.iter().filter(|v| is_buffer_view(v)).cloned();
                    let lent: Vec<abi::Type> = copies.chain(views).collect();
                    arms = hinted(arms, hint, &listed, &lent);
                }
                let admits_undefined = arms.iter().any(|a| matches!(a, Arm::Undefined));
                (arms, admits_undefined)
            })
            .collect();
        // No argument is a `never`, so nothing can call the overload.
        if let Some(i) = never {
            let message = format!(
                "{}: parameter `{}` is `never`, so the overload is uncallable and isn't lowered",
                cx.location(),
                pnames[i]
            );
            self.unlowered(cx, Some(js_name), message);
            return Vec::new();
        }
        // A parameter is omittable when optional, or when it admits
        // `undefined` and every parameter after it is omittable.
        let mut omittable = vec![false; fixed.len()];
        let mut trailing = true;
        for i in (0..fixed.len()).rev() {
            omittable[i] = fixed[i].optional || (trailing && arms[i].1);
            trailing &= omittable[i];
        }
        let first_cut = (0..=fixed.len())
            .find(|&k| omittable[k..].iter().all(|&o| o))
            .unwrap_or(fixed.len());
        let rest_ty = rest.map(|r| {
            let rcx = cx.param(&r.name, r.js_name.as_ref().unwrap_or(&r.name));
            match self.ty(&r.type_ref, &rcx) {
                t @ abi::Type::Array(_) => t,
                t => abi::Type::Array(Box::new(t)),
            }
        });
        let mut out = Vec::new();
        'cut: for cut in first_cut..=fixed.len() {
            // A rest argument follows every fixed one, so it rides only on
            // the full cut: omitting a parameter before it would shift it.
            let spread = rest.is_some() && cut == fixed.len();
            let mut choices: Vec<Vec<Arm>> = Vec::new();
            for i in 0..cut {
                let followed = i + 1 < cut || spread;
                let mut a: Vec<Arm> = arms[i]
                    .0
                    .iter()
                    .filter(|a| !matches!(a, Arm::Undefined))
                    .cloned()
                    .collect();
                // An absent argument the call still has to pass rides on the
                // first value arm as `T?`, or is passed as `undefined`.
                let absent = arms[i].1 || fixed[i].optional;
                if absent && (followed || !omittable[i]) {
                    match a.iter_mut().find(|a| matches!(a, Arm::Value(_))) {
                        Some(Arm::Value(t)) => {
                            // `x?: T | null` is three states under
                            // `--strict-nullable`, else one absence.
                            let v = std::mem::replace(t, abi::Type::Unit);
                            *t = with_empties(v, false, true, self.opts.strict_nullable);
                        }
                        _ => a.push(Arm::Undefined),
                    }
                } else if absent && omittable[i] && !cx.export {
                    // Omitting the argument is its `undefined`, so a value
                    // arm keeps only the `null` that's left: none by
                    // default, as for `T | undefined`, and `T!` under
                    // `--strict-nullable`.
                    if let Some(Arm::Value(t)) = a.iter_mut().find(|a| matches!(a, Arm::Value(_))) {
                        let (v, undefined, null) =
                            split_empties(std::mem::replace(t, abi::Type::Unit));
                        *t = match (undefined || null) && self.opts.strict_nullable {
                            true => abi::Type::optional(v, true),
                            false => v,
                        };
                    }
                }
                if a.is_empty() {
                    // With no value to give, passing the last argument's
                    // `undefined` is the call that omits it.
                    if !followed && omittable[i] {
                        continue 'cut;
                    }
                    a.push(Arm::Undefined);
                }
                choices.push(a);
            }
            for combo in product(&choices) {
                let mut v = Variant {
                    params: Vec::new(),
                    args: Vec::new(),
                    shaped: false,
                    slots: Vec::new(),
                    lets: Vec::new(),
                };
                for (i, arm) in combo.into_iter().enumerate() {
                    let name = &pnames[i];
                    match arm {
                        Arm::Value(_) if made[i].is_some() => {
                            v.make(name, made[i].as_ref().unwrap(), fills[i].1.clone());
                        }
                        Arm::Value(t) => {
                            let view = matches!(t, abi::Type::View { .. });
                            v.push_param(name, t, tags[i].clone());
                            let p = v.params.last_mut().unwrap();
                            p.unshared = view && unshared[i];
                            if !fills[i].1.is_empty() {
                                v.fill_last(fills[i].1.clone());
                            }
                        }
                        Arm::Const(lit) => v.push_const(name, lit),
                        Arm::Undefined => {
                            v.args.push(abi::Expr::Undefined);
                            v.shaped = true;
                        }
                    }
                }
                if let (true, Some(t)) = (spread, &rest_ty) {
                    let name = &pnames[fixed.len()];
                    // The declaration's own: no template says it.
                    v.params.push(abi::Param {
                        rest: true,
                        ..param(name, t.clone())
                    });
                    v.args.push(abi::Expr::Spread(name.clone()));
                    v.slots.push(Slot::Param {
                        name: name.clone(),
                        ty: t.clone(),
                        rest: true,
                        tag: None,
                    });
                }
                out.push(v);
            }
        }
        out
    }
}

impl Variant {
    /// Fill the parameter just pushed: the call passes a copy of it with
    /// `fields` set, made when the parameter is absent.
    fn fill_last(&mut self, fields: Vec<(String, abi::Expr)>) {
        let (Some(p), Some(Slot::Param { ty, .. }), Some(arg)) = (
            self.params.last_mut(),
            self.slots.last_mut(),
            self.args.last_mut(),
        ) else {
            return;
        };
        if !matches!(p.ty, abi::Type::Nullable(_, _)) {
            p.ty = abi::Type::Nullable(Box::new(p.ty.clone()), false);
            *ty = p.ty.clone();
        }
        *arg = abi::Expr::Fill {
            over: Some(p.name.clone()),
            fields,
        };
        self.shaped = true;
    }

    fn push_param(&mut self, name: &str, ty: abi::Type, tag: Option<String>) {
        self.slots.push(Slot::Param {
            name: name.into(),
            ty: ty.clone(),
            rest: false,
            tag,
        });
        self.params.push(param(name, ty));
        self.args.push(abi::Expr::name(name));
    }

    /// Pass a `dictionary` the bridge makes, with `fields` set, where the
    /// caller would have nothing to set on it: no parameter.
    fn make(&mut self, name: &str, dictionary: &abi::Path, fields: Vec<(String, abi::Expr)>) {
        let mut new = dictionary.segments.clone();
        new.push("new".into());
        self.lets.push(abi::JsEntry::Let(
            name.into(),
            abi::Expr::Ref {
                path: new,
                call: Some(Vec::new()),
            },
        ));
        if let Some((_, abi::Expr::Lit(value))) = fields.first() {
            self.slots.push(Slot::Const {
                name: name.into(),
                value: value.clone(),
            });
        }
        self.args.push(abi::Expr::Fill {
            over: Some(name.into()),
            fields,
        });
        self.shaped = true;
    }

    fn push_const(&mut self, name: &str, value: abi::Literal) {
        self.args.push(abi::Expr::Lit(value.clone()));
        self.slots.push(Slot::Const {
            name: name.into(),
            value,
        });
        self.shaped = true;
    }
}

/// Whether `t` admits every value: `any`, `unknown`, or a union with one.
fn is_top(t: &TypeRef) -> bool {
    match t {
        TypeRef::Any | TypeRef::Unknown => true,
        TypeRef::Union(u) => u.members().iter().any(is_top),
        _ => false,
    }
}

fn product(choices: &[Vec<Arm>]) -> Vec<Vec<Arm>> {
    let mut out = vec![Vec::new()];
    for c in choices {
        out = out
            .into_iter()
            .flat_map(|prefix| {
                c.iter().map(move |a| {
                    let mut p = prefix.clone();
                    p.push(a.clone());
                    p
                })
            })
            .collect();
    }
    out
}

/// The type parameter the rest parameter is typed by, when bounded by an
/// array or tuple (`...args: Args` with `Args extends any[]`).
fn rest_tparam<'a>(tparams: &'a [TypeParam], params: &[Param]) -> Option<&'a TypeParam> {
    let rest = params.last().filter(|p| p.variadic)?;
    let TypeRef::Reference {
        segments,
        generic_args,
        ..
    } = &rest.type_ref
    else {
        return None;
    };
    tparams.iter().find(|p| {
        matches!(&segments[..], [n] if *n == p.name)
            && generic_args.is_empty()
            && matches!(p.constraint, Some(TypeRef::Array(_) | TypeRef::Tuple(_)))
    })
}

/// The arms of a value read whole as `t`, beside `null` and `undefined`.
fn whole(t: abi::Type, null: bool, undefined: bool, strict: bool) -> Vec<Arm> {
    absent_arms(vec![Arm::Value(t)], null, undefined, strict)
}

/// `null` rides on the first value arm, as `T!`, or beside
/// `undefined` as `T?!` under `--strict-nullable` and plain `T?` otherwise
/// (IR.md §9). Only without a value arm is it a constant.
fn absent_arms(mut arms: Vec<Arm>, null: bool, undefined: bool, strict: bool) -> Vec<Arm> {
    if null {
        match arms.iter_mut().find(|a| matches!(a, Arm::Value(_))) {
            Some(Arm::Value(t)) => {
                let v = std::mem::replace(t, abi::Type::Unit);
                *t = with_empties(v, true, undefined, strict);
            }
            _ => arms.push(Arm::Const(abi::Literal::Null)),
        }
    }
    if undefined || arms.is_empty() {
        arms.push(Arm::Undefined);
    }
    arms
}

/// The empties of a setter's value arm: `T!` where the type admits
/// `null`, and `T` otherwise, in either mode. A setter not called writes
/// nothing, so `null` is a write of its own where an omitted argument's
/// `undefined` stands for it.
fn set_empties(arms: &mut [Arm], strict: bool) {
    if let Some(Arm::Value(t)) = arms.iter_mut().find(|a| matches!(a, Arm::Value(_))) {
        let (v, undefined, null) = split_empties(std::mem::replace(t, abi::Type::Unit));
        // By default `T?` is `null` beside `undefined`: the latter alone
        // is its own arm.
        *t = match null || (undefined && !strict) {
            true => abi::Type::optional(v, true),
            false => v,
        };
    }
}

/// The symbol of a member the parse names by its key, `[Symbol.iterator]`.
fn symbol_key(name: &str) -> Option<&str> {
    name.strip_prefix("[Symbol.")?.strip_suffix(']')
}

/// Members keyed by a well-known symbol (`[Symbol.iterator]`) take its
/// name, with `@js(symbol = ...)` and no `name` (§6). Other symbol keys
/// have no IR form.
fn symbol_keys(out: &mut Vec<Overload>) {
    out.retain_mut(|o| {
        let name = match &o.member.kind {
            abi::MemberKind::Method(n) | abi::MemberKind::Get(n) | abi::MemberKind::Set(n) => n,
            _ => return true,
        };
        let Some(symbol) = symbol_key(name).map(str::to_string) else {
            return true;
        };
        if !ts_gen_abi::validate::WELL_KNOWN_SYMBOLS.contains(&symbol.as_str()) {
            return false;
        }
        match &mut o.member.kind {
            abi::MemberKind::Method(n) | abi::MemberKind::Get(n) | abi::MemberKind::Set(n) => {
                *n = symbol.clone()
            }
            abi::MemberKind::New(_) | abi::MemberKind::Const(..) => unreachable!(),
        }
        o.member
            .meta
            .attrs
            .js
            .retain(|e| !matches!(e, abi::JsEntry::Name(_)));
        o.member.meta.attrs.js.push(abi::JsEntry::Symbol(symbol));
        true
    });
}

/// `@js(index)` access by `key`: `at`, and `setAt` unless read-only.
pub(crate) fn index_members(
    key: abi::Type,
    read: abi::Type,
    write: Option<abi::Type>,
    is_static: bool,
) -> Vec<abi::Member> {
    let key_name = if key == abi::Type::Str { "key" } else { "i" };
    let member = |name: &str, params, result| abi::Member {
        meta: abi::Meta {
            attrs: abi::Attrs {
                js: vec![abi::JsEntry::Index],
                ..Default::default()
            },
            ..Default::default()
        },
        export: false,
        is_static,
        kind: abi::MemberKind::Method(name.into()),
        tparams: Vec::new(),
        params,
        result,
        throws: None,
    };
    let mut out = vec![member("at", vec![param(key_name, key.clone())], read)];
    if let Some(value) = write {
        out.push(member(
            "setAt",
            vec![param(key_name, key), param("value", value)],
            abi::Type::Unit,
        ));
    }
    out
}

/// The value arms made nullable in place of a `null` arm, and of an
/// `undefined` one too when `undefined` is set.
fn fold_absent(arms: Vec<Arm>, undefined: bool) -> Vec<Arm> {
    let absent = |a: &Arm| match a {
        Arm::Const(abi::Literal::Null) => true,
        Arm::Undefined => undefined,
        _ => false,
    };
    // A JS caller may pass either empty, which only `T?` reads as none.
    let arms: Vec<Arm> = arms
        .into_iter()
        .map(|a| match a {
            Arm::Value(t @ abi::Type::Nullable(..)) => Arm::Value(abi::Type::optional(t, false)),
            a => a,
        })
        .collect();
    let has_value = arms.iter().any(|a| matches!(a, Arm::Value(_)));
    if !has_value || !arms.iter().any(absent) {
        return arms;
    }
    arms.into_iter()
        .filter(|a| !absent(a))
        .map(|a| match a {
            Arm::Value(t) => Arm::Value(nullable(t)),
            other => other,
        })
        .collect()
}

/// A parameter's arms under its `{@slice …}` hint (IR.md §11). `lent` is
/// what a view is lent of beside the arms: the copies, `T[]`, its typed
/// arrays stand for, which no arm is, as a language derives a typed array's
/// copy itself, and each `ArrayBufferView` of its values.
///
/// * `view`: a `*T[]` view beside each typed array and `T[]` copy, and a
///   `*u8[]` beside a `buffer` and an `ArrayBufferView`, zero-copy over a
///   memory, and never `null` beside a handle that can be. `mut view` says
///   the callee writes into it too, as `*mut T[]`. A list of numbers is
///   lent as its view.
/// * `copy`: a list of numbers is passed as its typed array, `T[]`.
/// * `array`: the copy standing for a list, where one is `listed` beside
///   the typed array, is passed as the `Array` the list declares, `arr<T>`:
///   a list of numbers, or of `bigint` for a 64-bit copy. A typed array
///   alone takes none.
fn hinted(
    arms: Vec<Arm>,
    hint: SliceModeHint,
    listed: &[&abi::Type],
    lent: &[abi::Type],
) -> Vec<Arm> {
    use abi::Type as T;
    fn under_empties(t: T, f: &dyn Fn(T) -> T) -> T {
        match t {
            T::Nullable(inner, null) => T::Nullable(Box::new(under_empties(*inner, f)), null),
            t => f(t),
        }
    }
    let numbers = |t: &T| matches!(t, T::Scalar(s) if ts_gen_abi::validate::is_vec_element(*s));
    // Whether a list of `l` is the one a copy of `elem` stands for.
    let lists = |l: &T, elem: &T| match elem {
        T::Scalar(abi::Scalar::I64 | abi::Scalar::U64) => *l == T::BigInt,
        _ => matches!(l, T::Scalar(_)),
    };
    let stated = |t: T| match (hint, t) {
        (SliceModeHint::Copy, T::Array(elem)) if numbers(&elem) => T::Vec(elem),
        (SliceModeHint::View { mutable }, T::Array(elem)) if numbers(&elem) => {
            T::View { mutable, elem }
        }
        (SliceModeHint::Array, T::Vec(elem)) if listed.iter().any(|l| lists(l, &elem)) => {
            T::Array(elem)
        }
        (_, t) => t,
    };
    let view = |t: &T| {
        let SliceModeHint::View { mutable } = hint else {
            return None;
        };
        // The handle beside the view is what is `null`.
        let mut t = t;
        while let T::Nullable(inner, _) = t {
            t = inner;
        }
        let elem = match t {
            T::Vec(e) => e.clone(),
            // The bytes, whatever the view's own element is.
            t if *t == T::Buffer || is_buffer_view(t) => Box::new(T::Scalar(abi::Scalar::U8)),
            _ => return None,
        };
        Some(T::View { mutable, elem })
    };
    let mut out: Vec<Arm> = Vec::new();
    let mut push = |a: Arm| {
        // A list beside its typed array is the one copy, or the one view.
        if !out.contains(&a) {
            out.push(a);
        }
    };
    for a in arms {
        let a = match a {
            Arm::Value(t) => Arm::Value(under_empties(t, &stated)),
            a => a,
        };
        let view = match &a {
            Arm::Value(t) => view(t),
            _ => None,
        };
        push(a);
        // A `buffer` and a `u8[]` arm share the one view of bytes.
        if let Some(v) = view {
            push(Arm::Value(v));
        }
    }
    // A typed array's copy is no arm, but a hint states the view of it, or
    // the list it stands for.
    for c in lent {
        let stated = match hint {
            SliceModeHint::View { .. } => view(c),
            SliceModeHint::Array => Some(stated(c.clone())).filter(|t| t != c),
            SliceModeHint::Copy => None,
        };
        if let Some(t) = stated {
            push(Arm::Value(t));
        }
    }
    out
}

/// A typed array over an `ArrayBuffer` (`Uint8Array<ArrayBuffer>`), which
/// rejects a view of shared memory.
fn rejects_shared(t: &TypeRef) -> bool {
    match t {
        TypeRef::Union(u) => u.members().iter().any(rejects_shared),
        TypeRef::Reference {
            segments,
            generic_args,
        } => {
            segments.len() == 1
                && crate::ir::TypedArrayElement::of_typed_array(&segments[0]).is_some()
                && SharedMemory::of_typed_array_args(generic_args) == SharedMemory::Rejected
        }
        _ => false,
    }
}

/// The `ArrayBufferView` every view of a buffer is, by the name a `buffer`
/// folds it by.
fn is_buffer_view(t: &abi::Type) -> bool {
    matches!(t, abi::Type::Named(r)
        if r.args.is_empty() && r.path.segments.last().is_some_and(|n| n == "ArrayBufferView"))
}

fn nullable(t: abi::Type) -> abi::Type {
    match t {
        t @ abi::Type::Nullable(_, _) => t,
        t => abi::Type::Nullable(Box::new(t), false),
    }
}

/// A result whose absence crosses to JS as `null`: its `T?`, or its
/// `future<T?>`'s. A `T?!` already has both.
pub(super) fn with_null(t: abi::Type) -> abi::Type {
    match t {
        abi::Type::Nullable(t, _) if !matches!(*t, abi::Type::Nullable(..)) => {
            abi::Type::Nullable(t, true)
        }
        abi::Type::Future(v, e) => abi::Type::Future(Box::new(with_null(*v)), e),
        t => t,
    }
}

fn param(name: &str, ty: abi::Type) -> abi::Param {
    abi::Param {
        name: name.into(),
        ty,
        once: false,
        unshared: false,
        rest: false,
        span: abi::Span::default(),
    }
}

/// The JS arguments of `params` without a template: each in order, a rest
/// parameter spread.
fn default_args(params: &[abi::Param]) -> Vec<abi::Expr> {
    (params.iter())
        .map(|p| match p.rest {
            true => abi::Expr::Spread(p.name.clone()),
            false => abi::Expr::name(&p.name),
        })
        .collect()
}

impl Lowerer<'_> {
    /// The fields a dictionary parameter's type fixes to one literal: a
    /// required one typed by a string literal, or by exactly a type
    /// parameter the reference gives one; beside the type arguments giving
    /// them, which the caller no longer chooses.
    fn literal_fields(&self, t: &TypeRef, cx: &Tcx) -> LiteralFields {
        let t = t.split_empties().map_or_else(|| t.clone(), |(t, _)| t);
        let TypeRef::Reference {
            segments,
            generic_args,
        } = &t
        else {
            return Default::default();
        };
        let Some(id) = self.resolve_id(segments, cx) else {
            return Default::default();
        };
        let TypeKind::Interface(i) = &self.gctx.get_type(id).kind else {
            return Default::default();
        };
        if !self.is_dictionary(id, 0) {
            return Default::default();
        }
        let (mut args, mut out) = (Vec::new(), Vec::new());
        let mut fill = |field: &str, lit: &str| {
            out.push((
                field.to_string(),
                abi::Expr::Lit(abi::Literal::Str(lit.to_string())),
            ));
        };
        for m in &i.members {
            let Member::Getter(g) = m else { continue };
            if let (TypeRef::StringLiteral(lit), false) = (&g.type_ref, g.optional) {
                fill(&g.js_name, lit);
            }
            if !self.gctx.literal_fills.contains(&(id, g.js_name.clone())) {
                continue;
            }
            for (at, (tp, arg)) in i.type_params.iter().zip(generic_args).enumerate() {
                if let (TypeRef::StringLiteral(lit), true) =
                    (arg, crate::ir::is_type_param(&g.type_ref, &tp.name))
                {
                    fill(&g.js_name, lit);
                    args.push(at);
                }
            }
        }
        (args, out)
    }

    /// The dictionary a parameter's type names, when the call fills its
    /// every field with `fields`: the caller has nothing to set on it.
    fn constant_dictionary(
        &mut self,
        t: &TypeRef,
        fields: &[(String, abi::Expr)],
        cx: &Tcx,
    ) -> Option<abi::Path> {
        if fields.is_empty() {
            return None;
        }
        let t = t.split_empties().map_or_else(|| t.clone(), |(t, _)| t);
        let TypeRef::Reference { segments, .. } = &t else {
            return None;
        };
        let id = self.resolve_id(segments, cx)?;
        let TypeKind::Interface(i) = &self.gctx.get_type(id).kind else {
            return None;
        };
        let filled = |name: &str| fields.iter().any(|(f, _)| f == name);
        let constant = i.extends.is_empty()
            && i.members.iter().all(|m| match m {
                Member::Getter(g) => filled(&g.js_name),
                Member::Setter(s) => filled(&s.js_name),
                _ => false,
            });
        if !constant {
            return None;
        }
        match self.ty(&t, cx) {
            abi::Type::Named(r) => Some(r.path),
            _ => None,
        }
    }

    fn is_callback(&self, t: &abi::Type, from: &Place) -> bool {
        match t {
            abi::Type::Nullable(t, _) => self.is_callback(t, from),
            t => self.is_fn(t, from),
        }
    }
}

/// What makes a member cancellable: the parameter whose dictionary takes
/// the `signal`, and the paths of `AbortController` and `AbortSignal`.
struct Cancel {
    param: String,
    /// The parameter's position in the JS call.
    index: usize,
    /// The dictionary's path, when the bridge can make one (`@js(object)
    /// new()`).
    dictionary: Option<abi::Path>,
    /// The parameter before it that can carry a signal the call follows.
    carrier: Option<Carrier>,
    controller: abi::Path,
    signal: abi::Path,
}

/// A parameter that carries a signal of its own, and the class that is
/// made of it and the dictionary after it.
struct Carrier {
    param: String,
    class: abi::Path,
}

/// A declaration with an `AbortSignal` `signal`, as a type names it.
struct Signalled {
    id: TypeId,
    segments: Vec<String>,
    scope: ScopeId,
}

/// Whether `members` have a `signal` that is an `AbortSignal`.
fn has_signal(members: &[Member]) -> bool {
    members.iter().any(|m| {
        matches!(m, Member::Getter(g) if g.js_name == "signal"
            && g.type_ref.format_ts().contains("AbortSignal"))
    })
}

/// `t` without its `null` and `undefined`.
fn strip_empties(t: &TypeRef) -> TypeRef {
    t.split_empties().map_or_else(|| t.clone(), |(t, _)| t)
}

/// Make `v` cancellable through the object its carrier and its dictionary
/// make: the call is passed that object in the carrier's place, and in
/// the dictionary's a new one whose `signal` joins the object's, the one
/// the call follows, with a fresh controller's. Returns the `let` and
/// `cancel` entries: none where `v` doesn't pass the two as they are.
fn cancellable_as_made(v: &mut Variant, cancel: &Cancel, carrier: &Carrier) -> Vec<abi::JsEntry> {
    let path = |segments: Vec<String>, call: Option<Vec<abi::Expr>>| abi::Expr::Ref {
        path: segments,
        call,
    };
    let mut args = match v.shaped {
        true => v.args.clone(),
        false => default_args(&v.params),
    };
    let passed = |name: &str| {
        let param = v.params.iter().any(|p| p.name == name);
        (args.iter().position(|a| a.as_name() == Some(name))).filter(|_| param)
    };
    let Some(input) = passed(&carrier.param) else {
        return Vec::new();
    };
    let mut made = vec![abi::Expr::name(&carrier.param)];
    let dictionary = match v.params.iter().any(|p| p.name == cancel.param) {
        true => {
            made.push(abi::Expr::name(&cancel.param));
            passed(&cancel.param)
        }
        false => {
            let rest = v.params.iter().any(|p| p.rest);
            (!rest && args.len() <= cancel.index).then_some(cancel.index)
        }
    };
    let Some(dictionary) = dictionary else {
        return Vec::new();
    };
    let taken = |n: &str| {
        let bound = |e: &abi::JsEntry| matches!(e, abi::JsEntry::Let(x, _) if names::same(x, n));
        v.params.iter().any(|p| names::same(&p.name, n)) || v.lets.iter().any(bound)
    };
    let ctl = names::unique("ctl", taken);
    let class = carrier.class.segments.last().expect("a class's name");
    let object = names::unique(&names::camel(class), |n| taken(n) || names::same(n, &ctl));
    let mut new = carrier.class.segments.clone();
    new.push("new".into());
    let mut any = cancel.signal.segments.clone();
    any.push("any".into());
    let joined = path(
        any,
        Some(vec![abi::Expr::Array(vec![
            path(vec![object.clone(), "signal".into()], None),
            path(vec![ctl.clone(), "signal".into()], None),
        ])]),
    );
    if args.len() <= dictionary {
        args.resize(dictionary + 1, abi::Expr::Undefined);
    }
    args[input] = abi::Expr::name(&object);
    args[dictionary] = abi::Expr::Fill {
        over: None,
        fields: vec![("signal".into(), joined)],
    };
    v.args = args;
    v.shaped = true;
    let mut controller = cancel.controller.segments.clone();
    controller.push("new".into());
    vec![
        abi::JsEntry::Let(object, path(new, Some(made))),
        abi::JsEntry::Let(ctl.clone(), path(controller, Some(Vec::new()))),
        abi::JsEntry::Cancel(path(vec![ctl, "abort".into()], None)),
    ]
}

/// Make `v` cancellable through the `signal` of its dictionary parameter:
/// a fresh controller lives with the future, its signal fills the
/// dictionary, joined with one the caller set there, and dropping the
/// future aborts it. A variant without the parameter passes a dictionary
/// the bridge makes in its place. Returns the `let` and `cancel` entries.
fn cancellable(v: &mut Variant, cancel: &Cancel) -> Vec<abi::JsEntry> {
    if let Some(carrier) = &cancel.carrier {
        return cancellable_as_made(v, cancel, carrier);
    }
    let param = cancel.param.as_str();
    let path = |segments: Vec<String>, call: Option<Vec<abi::Expr>>| abi::Expr::Ref {
        path: segments,
        call,
    };
    let new = |class: &abi::Path| {
        let mut new = class.segments.clone();
        new.push("new".into());
        path(new, Some(Vec::new()))
    };
    let Some(p) = v.params.iter_mut().find(|p| p.name == param) else {
        let rest = v
            .slots
            .iter()
            .any(|s| matches!(s, Slot::Param { rest: true, .. }));
        let args = if v.shaped {
            v.args.len()
        } else {
            v.params.len()
        };
        let Some(dictionary) = cancel.dictionary.as_ref().filter(|_| !rest) else {
            return Vec::new();
        };
        if args > cancel.index {
            return Vec::new();
        }
        let taken = |n: &str| v.params.iter().any(|p| names::same(&p.name, n));
        let object = names::unique(param, taken);
        let ctl = names::unique("ctl", |n| taken(n) || names::same(n, &object));
        if !v.shaped {
            v.args = default_args(&v.params);
            v.shaped = true;
        }
        v.args.resize(cancel.index, abi::Expr::Undefined);
        v.args.push(abi::Expr::Fill {
            over: Some(object.clone()),
            fields: vec![(
                "signal".into(),
                path(vec![ctl.clone(), "signal".into()], None),
            )],
        });
        return vec![
            abi::JsEntry::Let(object, new(dictionary)),
            abi::JsEntry::Let(ctl.clone(), new(&cancel.controller)),
            abi::JsEntry::Cancel(path(vec![ctl, "abort".into()], None)),
        ];
    };
    // A fill creates the dictionary when it's absent.
    if !matches!(p.ty, abi::Type::Nullable(_, _)) {
        p.ty = abi::Type::Nullable(Box::new(p.ty.clone()), false);
    }
    if let Some(Slot::Param { ty, .. }) = v
        .slots
        .iter_mut()
        .find(|s| matches!(s, Slot::Param { name, .. } if name == param))
    {
        if !matches!(ty, abi::Type::Nullable(_, _)) {
            *ty = abi::Type::Nullable(Box::new(ty.clone()), false);
        }
    }
    let ctl = names::unique("ctl", |n| v.params.iter().any(|p| names::same(&p.name, n)));
    if !v.shaped {
        v.args = default_args(&v.params);
        v.shaped = true;
    }
    let mut any = cancel.signal.segments.clone();
    any.push("any".into());
    let joined = path(
        any,
        Some(vec![abi::Expr::Array(vec![
            path(vec![param.to_string(), "signal".into()], None),
            path(vec![ctl.clone(), "signal".into()], None),
        ])]),
    );
    for t in &mut v.args {
        match t {
            abi::Expr::Fill {
                over: Some(p),
                fields,
            } if p == param => {
                fields.push(("signal".into(), joined.clone()));
            }
            t if t.as_name() == Some(param) => {
                *t = abi::Expr::Fill {
                    over: Some(param.to_string()),
                    fields: vec![("signal".into(), joined.clone())],
                };
            }
            _ => {}
        }
    }
    vec![
        abi::JsEntry::Let(ctl.clone(), new(&cancel.controller)),
        abi::JsEntry::Cancel(path(vec![ctl, "abort".into()], None)),
    ]
}

/// A property an object is built with.
struct Field<'m> {
    /// As the object's declaration has it: a branch's own, of a
    /// discriminated union.
    get: &'m GetterMember,
    set: Option<&'m SetterMember>,
    /// As the interface reads it.
    read: &'m GetterMember,
    /// The declaration its types are read in, at the place of the
    /// interface that is built.
    cx: Tcx,
}

/// The properties `members` declare, read in `cx` as `read` has them.
fn fields<'m>(members: &'m [Member], read: &'m [Member], cx: &Tcx) -> Vec<Field<'m>> {
    let getter = |members: &'m [Member], js: &str| {
        members.iter().find_map(|m| match m {
            Member::Getter(g) if g.js_name == js => Some(g),
            _ => None,
        })
    };
    let field = |m: &'m Member| {
        let Member::Getter(get) = m else { return None };
        let set = members.iter().find_map(|m| match m {
            Member::Setter(s) if s.js_name == get.js_name => Some(s),
            _ => None,
        });
        let read = getter(read, &get.js_name)?;
        let cx = cx.clone();
        Some(Field { get, set, read, cx })
    };
    members.iter().filter_map(field).collect()
}

/// The parameter that takes the required property `js`: its name, or
/// where that is no identifier, or would read as a literal (`null`), its
/// words in lower camel case, which no property has by its words
/// (`taken`). The fill's field is still `js` (IR.md §7).
fn field_param(js: &str, taken: impl FnMut(&str) -> bool) -> String {
    let literal = |s: &str| ["undefined", "null", "true", "false"].contains(&s);
    if ts_gen_abi::text::is_ident(js) && !literal(js) {
        return js.to_string();
    }
    let mut words = names::camel(&names::pascal(js));
    if !words.starts_with(char::is_alphabetic) {
        words.insert(0, 'v');
    }
    if literal(&words) {
        words.push('_');
    }
    names::unique(&words, taken)
}

/// Whether `t` is the lib's `Record` over every string or number, as
/// written: an index signature, with no property of its own. Over any
/// other key it may be the properties its keys name.
fn is_index_record(t: &TypeRef) -> bool {
    let TypeRef::Reference {
        segments,
        generic_args,
    } = t
    else {
        return false;
    };
    let every = matches!(
        generic_args.as_slice(),
        [TypeRef::String | TypeRef::Number, _]
    );
    segments.len() == 1 && segments[0] == "Record" && every
}

/// Whether a setter of `set` writes what a getter of `get` reads (IR.md
/// §9): the one type, with `null` where the getter reads `null`, and only
/// where it may.
fn writes(set: &abi::Type, get: &abi::Type) -> bool {
    let (s, su, sn) = split_empties(set.clone());
    let (g, gu, gn) = split_empties(get.clone());
    let null = sn || su;
    (null || !gn) && (!null || gn || gu) && s == g
}

/// A field's arm as an object constructor fills it: the enum of one
/// literal (IR.md §8) is that literal, and its `null` another.
fn filled(a: Arm) -> Vec<Arm> {
    let Arm::Value(t) = &a else {
        return vec![a];
    };
    let (v, _, null) = split_empties(t.clone());
    match v {
        abi::Type::Union(arms) => match arms.as_slice() {
            [abi::Type::Lit(l)] => {
                let mut out = vec![Arm::Const(l.clone())];
                out.extend(null.then_some(Arm::Const(abi::Literal::Null)));
                out
            }
            _ => vec![a],
        },
        _ => vec![a],
    }
}

/// Whether a property read as `p`, a union of `arms`, holds a `v` of the
/// arms `vs` (IR.md §7): `p` itself, `p` less its empties, or arms of its
/// union.
fn holds(p: &abi::Type, arms: &[abi::Type], v: &abi::Type, vs: &[abi::Type]) -> bool {
    let (p, pu, pn) = split_empties(p.clone());
    let (v, vu, vn) = split_empties(v.clone());
    let held = p == v || p == abi::Type::Any || vs.iter().all(|v| arms.contains(v));
    (pu || !vu) && (pn || !vn) && held
}

/// Whether a property read as `p`, a union of `arms`, holds the constant
/// `v`.
fn holds_literal(p: &abi::Type, arms: &[abi::Type], v: &abi::Literal) -> bool {
    use abi::{Literal as L, Scalar, Type as T};
    let (p, _, null) = split_empties(p.clone());
    let arm = |a: &T| match (a, v) {
        (T::Any, _) => true,
        (T::Lit(l), _) => l == v,
        (T::Str | T::StrBox, L::Str(_)) => true,
        (T::Scalar(s) | T::ScalarBox(s), L::Bool(_)) => *s == Scalar::Bool,
        (T::Scalar(s) | T::ScalarBox(s), L::Int(_)) => *s != Scalar::Bool,
        _ => false,
    };
    match v {
        L::Null => null || p == T::Any,
        _ => arms.iter().any(arm),
    }
}

impl<'a> Lowerer<'a> {
    /// The properties of the dictionary `id`, a parent's before its own
    /// and a redeclared one where it's redeclared. An error says what
    /// keeps them from being listed.
    fn properties(&mut self, id: TypeId, cx: &Tcx, depth: usize) -> Result<Vec<Field<'a>>, String> {
        let gctx = self.gctx;
        let TypeKind::Interface(i) = &gctx.get_type(id).kind else {
            return Ok(Vec::new());
        };
        let plain = |m: &Member| {
            matches!(
                m,
                Member::Getter(_) | Member::Setter(_) | Member::IndexSignature(_)
            )
        };
        if depth > 16 || (depth > 0 && !i.members.iter().all(plain)) {
            return Err(format!("its parent `{}` isn't a dictionary", i.js_name));
        }
        let keyed = self.symbol_members(id, &i.js_name);
        let keyed = keyed.iter().find_map(|m| match m {
            Member::Getter(g) if !g.optional => Some(&g.js_name),
            _ => None,
        });
        if let Some(js) = keyed {
            return Err(format!("its required `{js}` isn't named by an identifier"));
        }
        let mut out: Vec<Field<'a>> = Vec::new();
        for h in &i.extends {
            let hcx = cx.at(h.scope);
            let parent = self.parent_id(&h.type_ref, &hcx);
            if parent.is_none() && is_index_record(&h.type_ref) {
                continue;
            }
            let parent = parent.zip(self.parent(&h.type_ref, &hcx));
            let parent = parent.and_then(|(pid, r)| match &gctx.get_type(pid).kind {
                TypeKind::Interface(p) => Some((pid, p, r)),
                _ => None,
            });
            let Some((pid, p, r)) = parent else {
                let parent = h.type_ref.format_ts();
                return Err(format!(
                    "its parent `{parent}` isn't an interface of the input"
                ));
            };
            // The parent's type parameters are the arguments it's extended at.
            let kept = p
                .type_params
                .iter()
                .filter(|t| !self.dropped(t, p.body_scope));
            let kept: Vec<&TypeParam> = kept.collect();
            if kept.len() != r.args.len() {
                return Err(format!(
                    "its parent `{}` leaves a type argument out",
                    p.js_name
                ));
            }
            let mut subst = (*cx.subst).clone();
            subst.extend(kept.iter().map(|t| t.name.clone()).zip(r.args));
            let pcx = Tcx {
                scope: p.body_scope,
                owner: Some(p.js_name.clone()),
                subst: std::rc::Rc::new(subst),
                ..cx.clone()
            };
            for f in self.properties(pid, &pcx, depth + 1)? {
                out.retain(|o| o.get.js_name != f.get.js_name);
                out.push(f);
            }
        }
        for f in fields(&i.members, &i.members, cx) {
            out.retain(|o| o.get.js_name != f.get.js_name);
            out.push(f);
        }
        Ok(out)
    }

    /// The arms of `t`, read at `from`: a union's, each set of string
    /// literals as its literals (IR.md §8), or `t` alone.
    fn arms_of(&self, t: &abi::Type, from: &Place) -> Vec<abi::Type> {
        let arms = match t {
            abi::Type::Union(arms) => arms.as_slice(),
            t => std::slice::from_ref(t),
        };
        let lit = |s| abi::Type::Lit(abi::Literal::Str(s));
        let arm = |a: &abi::Type| match self.literal_set(a, from) {
            Some(set) => set.into_iter().map(lit).collect(),
            None => vec![a.clone()],
        };
        arms.iter().flat_map(arm).collect()
    }

    /// The object constructors of a dictionary (IR.md §7): one set of
    /// properties per branch, a discriminated union's named for the literal
    /// its `discriminant` holds. Where the properties can't be listed, or
    /// IR.md leaves what they state open, it's the empty object's alone.
    fn object_ctors(
        &mut self,
        branches: Result<Vec<Vec<Field<'_>>>, String>,
        discriminant: Option<&str>,
        cx: &Tcx,
    ) -> Vec<Overload> {
        let stated = branches.and_then(|branches| {
            let mut out = Vec::new();
            for fields in &branches {
                out.extend(self.builds(fields, discriminant)?);
            }
            let keys: Vec<String> = out.iter().map(|o| local_key(&o.member)).collect();
            match keys.iter().enumerate().all(|(i, k)| !keys[..i].contains(k)) {
                true => Ok(out),
                false => Err("two of its constructors would share a key".into()),
            }
        });
        stated.unwrap_or_else(|why| {
            let at = cx.location();
            let warning =
                format!("{at}: {why}, so `new()` builds the empty object and requires nothing");
            if let Some(holder) = &cx.holder {
                self.requires_nothing
                    .push((holder.clone(), warning.clone()));
            }
            self.warn(warning);
            self.builds(&[], None).unwrap_or_default()
        })
    }

    /// The constructors that build an object of `fields`: each required
    /// one is a parameter as its setter takes it, and a constant where it
    /// holds one literal, which names the constructor where it's the
    /// `discriminant`. None where one holds no value.
    fn builds(
        &mut self,
        fields: &[Field<'_>],
        discriminant: Option<&str>,
    ) -> Result<Vec<Overload>, String> {
        let strict = self.opts.strict_nullable;
        // Each required property, the parameter that takes it and its arms.
        let mut choices: Vec<(&str, String, Vec<Arm>)> = Vec::new();
        for f in fields.iter().filter(|f| !f.get.optional) {
            let js = f.get.js_name.as_str();
            let (ty, scope) = match f.set {
                Some(s) => (&s.type_ref, s.scope),
                None => (&f.get.type_ref, f.get.scope),
            };
            let cx = f.cx.at(scope).anchored(js).set();
            let mut raw = Vec::new();
            self.arm_leaves(ty, &cx, &mut raw);
            if raw.is_empty() {
                return Ok(Vec::new());
            }
            let hint = f.set.and_then(|s| s.slice_mode);
            let mut arms = self.written(js, ty, hint, &cx);
            // A field of one literal is no choice: the object is made with
            // it.
            arms = arms.into_iter().flat_map(filled).collect();
            let undefined = arms.contains(&Arm::Undefined);
            arms.retain(|a| *a != Arm::Undefined);
            if arms.is_empty() {
                continue;
            }
            // Another property's name is a parameter's where it is an
            // identifier.
            let named = |f: &Field, n: &str| {
                let other = &f.get.js_name;
                other != js && ts_gen_abi::text::is_ident(other) && names::same(other, n)
            };
            let name = field_param(js, |n| {
                fields.iter().any(|f| named(f, n)) || choices.iter().any(|c| names::same(&c.1, n))
            });
            // An absent one rides on the first value arm, as an argument's.
            if let (true, Some(Arm::Value(t))) = (
                undefined,
                arms.iter_mut().find(|a| matches!(a, Arm::Value(_))),
            ) {
                *t = with_empties(std::mem::replace(t, abi::Type::Unit), false, true, strict);
            }
            let rcx = f.cx.at(f.read.scope).anchored(js);
            let (read, js_null) = self.result(&f.read.type_ref, &rcx, f.read.optional);
            let read = if js_null { with_null(read) } else { read };
            // Its arms as they're written, through an alias of them, and
            // each typed array's copy (IR.md §11).
            let mut own = Vec::new();
            self.arm_leaves(&f.read.type_ref, &rcx.set(), &mut own);
            let own = Leaves::of(own.into_iter().map(|(l, _)| l).collect());
            let (own, _) = self.join(own.value(), &rcx, Read::Inner);
            let mut own = self.arms_of(&own, &rcx.place);
            own.extend(pair_typed_arrays(own.clone()));
            // A hinted list is written as the hint states it.
            let stated = |t: &abi::Type| match (hint?, t) {
                (SliceModeHint::Array, abi::Type::Vec(e)) => Some(abi::Type::Array(e.clone())),
                (SliceModeHint::Array, _) => None,
                (_, abi::Type::Array(e)) if matches!(**e, abi::Type::Scalar(_)) => {
                    Some(abi::Type::Vec(e.clone()))
                }
                _ => None,
            };
            let stated: Vec<abi::Type> = own.iter().filter_map(stated).collect();
            own.extend(stated);
            let held = |a: &Arm| match a {
                Arm::Value(t) => {
                    let arms = self.arms_of(&split_empties(t.clone()).0, &rcx.place);
                    holds(&read, &own, t, &arms)
                }
                Arm::Const(l) => holds_literal(&read, &own, l),
                Arm::Undefined => true,
            };
            if let Some(a) = arms.iter().find(|a| !held(a)) {
                let written = match a {
                    Arm::Value(t) => print_type(t),
                    Arm::Const(l) => print_type(&abi::Type::Lit(l.clone())),
                    Arm::Undefined => String::new(),
                };
                return Err(format!(
                    "its required `{js}` is written as `{written}`, which isn't its `{}` or an arm of it",
                    print_type(&read)
                ));
            }
            choices.push((js, name, arms));
        }
        let mut out = Vec::new();
        let combos: Vec<Vec<Arm>> = choices.iter().map(|c| c.2.clone()).collect();
        for combo in product(&combos) {
            let mut v = Variant {
                params: Vec::new(),
                args: Vec::new(),
                shaped: false,
                slots: Vec::new(),
                lets: Vec::new(),
            };
            let mut fill = Vec::new();
            for ((js, name, _), arm) in choices.iter().zip(combo) {
                let value = match arm {
                    Arm::Value(t) => {
                        v.push_param(name, t, None);
                        abi::Expr::name(name)
                    }
                    Arm::Const(value) => {
                        if discriminant == Some(*js) {
                            let name = js.to_string();
                            let value = value.clone();
                            v.slots.push(Slot::Const { name, value });
                        }
                        abi::Expr::Lit(value)
                    }
                    Arm::Undefined => continue,
                };
                fill.push((js.to_string(), value));
            }
            let named = v.slots.iter().any(|s| matches!(s, Slot::Const { .. }));
            let unit = abi::Type::Unit;
            let mut o = build(&Form::Ctor, false, v, Vec::new(), unit, false, None, None);
            let object = abi::JsEntry::Object(abi::Expr::object(fill));
            o.member.meta.attrs.js.push(object);
            out.push(o);
            if named {
                let last = out.len() - 1;
                rename_group(&mut out, &[last]);
            }
        }
        Ok(out)
    }
}

#[allow(clippy::too_many_arguments)]
fn build(
    form: &Form,
    is_static: bool,
    v: Variant,
    tparams: Vec<abi::TypeParam>,
    result: abi::Type,
    js_null: bool,
    throws: Option<abi::Path>,
    doc: Option<String>,
) -> Overload {
    let slots = v.slots;
    let mut js = Vec::new();
    let kind = match form {
        Form::Method(n) => {
            let name = names::escape_member(n);
            js.extend(names::rename(&name, n));
            abi::MemberKind::Method(name)
        }
        Form::Ctor => abi::MemberKind::New(None),
        Form::Set(n) => {
            let name = names::escape_member(n);
            js.extend(names::rename(&name, n));
            abi::MemberKind::Set(name)
        }
    };
    if v.shaped {
        js.push(abi::JsEntry::Args(v.args));
    }
    let member = abi::Member {
        meta: abi::Meta {
            doc,
            attrs: abi::Attrs {
                js,
                ..Default::default()
            },
            ..Default::default()
        },
        export: false,
        is_static,
        kind,
        tparams,
        params: v.params,
        result: if js_null { with_null(result) } else { result },
        throws,
    };
    Overload { member, slots }
}

/// A TypeScript accessor pair that is no one field (IR.md §6): a setter
/// of a type other than its getter's less `undefined`, or more than one
/// setter. Its getter and setters are methods that read and write the JS
/// property, `@js(getter, name = "style") getStyle()` and `@js(setter,
/// name = "style") setStyle(value: str)`, numbered where a member has the
/// name. It runs once unions are named, when two of one name are one type.
/// `one` says where a setter writes what a getter reads however each
/// spells its type, as the validator does.
pub(crate) fn accessors_apart(
    members: &mut [abi::Member],
    one: &dyn Fn(&abi::Member, &abi::Member) -> bool,
    diagnostics: &mut Vec<String>,
) {
    let js = |m: &abi::Member| match &m.kind {
        abi::MemberKind::Get(n) | abi::MemberKind::Set(n) => {
            Some((js_name(m).unwrap_or_else(|| n.clone()), m.is_static))
        }
        _ => None,
    };
    let mut seen = Vec::new();
    for i in 0..members.len() {
        let m = &members[i];
        let Some(field) = js(m).filter(|_| matches!(m.kind, abi::MemberKind::Set(_))) else {
            continue;
        };
        if seen.contains(&field) || m.meta.attrs.js.symbol().is_some() {
            continue;
        }
        seen.push(field.clone());
        // A setter of a constant writes no value of its own (IR.md §6):
        // it stays a setter, beside the field or the two methods.
        let of = |set: bool| -> Vec<usize> {
            (0..members.len())
                .filter(|&j| js(&members[j]).as_ref() == Some(&field))
                .filter(|&j| matches!(members[j].kind, abi::MemberKind::Set(_)) == set)
                .filter(|&j| !set || !members[j].params.is_empty())
                .collect()
        };
        let (sets, gets) = (of(true), of(false));
        let one = match (&sets[..], gets.first()) {
            ([s], Some(&g)) => match members[*s].params.as_slice() {
                [p] => writes(&p.ty, &members[g].result) || one(&members[*s], &members[g]),
                _ => true,
            },
            ([] | [_], _) => true,
            _ => false,
        };
        if one {
            continue;
        }
        let (name, _) = field;
        let cap = |prefix: &str| {
            let mut c = name.chars();
            let first: String = c
                .next()
                .map(|f| f.to_uppercase().collect())
                .unwrap_or_default();
            names::escape_member(&format!("{prefix}{first}{}", c.as_str()))
        };
        for (at, flag) in gets
            .iter()
            .map(|&g| (g, abi::JsEntry::Getter))
            .chain(sets.iter().map(|&s| (s, abi::JsEntry::Setter)))
        {
            let base = cap(if flag == abi::JsEntry::Getter {
                "get"
            } else {
                "set"
            });
            let mut m = members[at].clone();
            // The method's other entries stay: it is the accessor still.
            let js = &mut m.meta.attrs.js;
            js.retain(|e| !matches!(e, abi::JsEntry::Name(_)));
            js.splice(0..0, [flag, abi::JsEntry::Name(name.clone())]);
            let taken = |n: &str| {
                let mut probe = m.clone();
                probe.kind = abi::MemberKind::Method(n.to_string());
                let key = local_key(&probe);
                (members.iter().enumerate()).any(|(j, o)| j != at && local_key(o) == key)
            };
            let to = names::unique(&base, taken);
            if to != base {
                diagnostics.push(format!(
                    "overloads of `{base}` collide; one is renamed `{to}`"
                ));
            }
            m.kind = abi::MemberKind::Method(to);
            members[at] = m;
        }
    }
}

/// The constant a readonly property of one numeric literal is (IR.md §6),
/// of the scalar its first `@tw-abi` tag states, which [`one_constants`]
/// holds to the one its tags state. None where the IR has no constant of
/// it: under a name it escapes or a symbol's key, of a value the scalar
/// doesn't hold, or of one that is no finite number.
fn constant(js: &str, ty: &TypeRef, doc: Option<String>, is_static: bool) -> Option<abi::Member> {
    let TypeRef::NumberLiteral(n, width) = ty else {
        return None;
    };
    let scalar = (width.0.first()).map_or(abi::Scalar::F64, |s| s.scalar.scalar());
    let value = num_literal(*n);
    let named = names::escape_member(js) == js && symbol_key(js).is_none();
    (named && n.is_finite() && scalar.holds(&value)).then(|| abi::Member {
        meta: abi::Meta {
            doc,
            ..Default::default()
        },
        export: false,
        is_static,
        kind: abi::MemberKind::Const(js.into(), value),
        tparams: Vec::new(),
        params: Vec::new(),
        result: abi::Type::Scalar(scalar),
        throws: None,
    })
}

/// The getter of its literal that a constant is where the IR has no
/// constant of it.
pub(crate) fn constant_getter(m: &mut abi::Member) {
    if let abi::MemberKind::Const(name, value) = &m.kind {
        m.result = abi::Type::Union(vec![abi::Type::Lit(value.clone())]);
        m.kind = abi::MemberKind::Get(name.clone());
    }
}

/// The getters of `items` that a constant would be, each by where it is
/// declared and its JS name: a value of a namespace or of a module, and a
/// static of a class or an `enum`.
pub(crate) fn value_getters(
    items: &[abi::Decl],
    at: &mut Location,
    out: &mut HashSet<(Location, String)>,
) {
    let getter = |m: &abi::Member| match (&m.kind, property(m)) {
        (abi::MemberKind::Get(_), Some((name, _))) => Some(name),
        _ => None,
    };
    for d in items {
        match d {
            abi::Decl::Member(m) => out.extend(getter(m).map(|name| (at.clone(), name))),
            abi::Decl::Class(abi::Class { name, members, .. })
            | abi::Decl::Enum(abi::Enum { name, members, .. }) => {
                at.path.push(name.clone());
                let statics = members.iter().filter(|m| m.is_static);
                out.extend(statics.filter_map(getter).map(|name| (at.clone(), name)));
                at.path.pop();
            }
            abi::Decl::Namespace(n) => {
                at.path.push(n.name.clone());
                value_getters(&n.items, at, out);
                at.path.pop();
            }
            abi::Decl::Module(m) => {
                let mut at = Location {
                    module: Some(m.spec.clone()),
                    path: Vec::new(),
                };
                value_getters(&m.items, &mut at, out);
            }
            abi::Decl::Alias(_) => {}
        }
    }
}

/// The property a getter, a setter or a constant is of, and whether it is
/// a static one.
fn property(m: &abi::Member) -> Option<(String, bool)> {
    match &m.kind {
        abi::MemberKind::Get(n) | abi::MemberKind::Set(n) | abi::MemberKind::Const(n, _)
            if m.meta.attrs.js.symbol().is_none() =>
        {
            Some((js_name(m).unwrap_or_else(|| n.clone()), m.is_static))
        }
        _ => None,
    }
}

/// Makes one constant of its declarations among `items`, which are the
/// constants of one name and value: the first, with the first doc among
/// them, stating what a declaration of their blocks does
/// ([`Stated::merge`]). Its scalar is the one their tags state, which `stated` gives by
/// its name and value, and where they state two it is the getter of its
/// literal. A later constant of the name with another value is left out,
/// and returned with the first's value and its own.
pub(crate) fn one_constants<T>(
    items: &mut Vec<T>,
    member: impl Fn(&mut T) -> Option<&mut abi::Member>,
    stated: impl Fn(&str, &abi::Literal) -> Vec<abi::Scalar>,
) -> Vec<(String, abi::Literal, abi::Literal)> {
    let mut firsts: Vec<((String, bool), abi::Literal, usize)> = Vec::new();
    let mut again = vec![false; items.len()];
    let mut others = Vec::new();
    for i in 0..items.len() {
        let Some(m) = member(&mut items[i]) else {
            continue;
        };
        let abi::MemberKind::Const(name, value) = &m.kind else {
            continue;
        };
        let (key, value) = ((name.clone(), m.is_static), value.clone());
        let later = m.meta.clone();
        match firsts.iter().find(|(k, ..)| *k == key) {
            Some((_, first, at)) => {
                again[i] = true;
                if *first == value {
                    declared_again(&mut member(&mut items[*at]).unwrap().meta, &later);
                } else {
                    others.push((key.0, first.clone(), value));
                }
            }
            None => firsts.push((key, value, i)),
        }
    }
    for ((name, _), value, first) in &firsts {
        let first = member(&mut items[*first]).unwrap();
        match stated(name, value)[..] {
            [] => {}
            [scalar] => first.result = abi::Type::Scalar(scalar),
            _ => constant_getter(first),
        }
    }
    let mut again = again.into_iter();
    items.retain(|_| !again.next().unwrap());
    others
}

/// `doc` without what it states.
fn text_of(doc: &Option<String>) -> Option<String> {
    match Stated::of(doc).is_empty() {
        true => doc.clone(),
        false => Stated::split(doc.as_deref()).0,
    }
}

/// What a constant states with `later`, a later declaration of it: the
/// first text of the two, and what a declaration of two blocks does, with
/// the features of the namespace either folds from.
fn declared_again(meta: &mut abi::Meta, later: &abi::Meta) {
    let (mut stated, other) = (Stated::of(&meta.doc), Stated::of(&later.doc));
    meta.doc = match stated.is_empty() && other.is_empty() {
        true => meta.doc.take().or_else(|| later.doc.clone()),
        false => {
            stated.merge(&other);
            stated.onto(&text_of(&meta.doc).or_else(|| text_of(&later.doc)))
        }
    };
    for f in &later.attrs.feature {
        if !meta.attrs.feature.contains(f) {
            meta.attrs.feature.push(f.clone());
        }
    }
}

/// Holds each constant of `members` to being the one property of its name
/// (IR.md §6): beside a getter, a setter or another constant of the name,
/// it is the getter of its literal.
pub(crate) fn lone_constants(members: &mut [&mut abi::Member]) {
    let beside: Vec<usize> = (0..members.len())
        .filter(|&i| matches!(members[i].kind, abi::MemberKind::Const(..)))
        .filter(|&i| {
            let of = property(members[i]);
            (members.iter().enumerate()).any(|(j, o)| j != i && property(o) == of)
        })
        .collect();
    for i in beside {
        constant_getter(members[i]);
    }
}

/// [`lone_constants`] for the members of a class or an enum, where an
/// instance property of a static constant's name and value, with no
/// setter, declares the constant again: it is left out, with what it
/// states, and its text is the doc of a constant that has none. A
/// property in `held` is the class's member, and stays.
pub(crate) fn settle_constants(out: &mut Vec<Overload>, held: &HashSet<String>) {
    lone_constants(&mut out.iter_mut().map(|o| &mut o.member).collect::<Vec<_>>());
    let written: HashSet<String> = (out.iter())
        .filter(|o| matches!(o.member.kind, abi::MemberKind::Set(_)) && !o.member.is_static)
        .filter_map(|o| property(&o.member).map(|(name, _)| name))
        .collect();
    let mut docs: HashMap<String, Option<String>> = HashMap::new();
    let constants: Vec<(String, abi::Type)> = (out.iter())
        .filter_map(|o| match &o.member.kind {
            abi::MemberKind::Const(name, value) if o.member.is_static => Some((
                name.clone(),
                abi::Type::Union(vec![abi::Type::Lit(value.clone())]),
            )),
            _ => None,
        })
        .collect();
    out.retain(|o| {
        let m = &o.member;
        let again = matches!(m.kind, abi::MemberKind::Get(_))
            && m.throws.is_none()
            && property(m).is_some_and(|(name, is_static)| {
                !is_static
                    && !written.contains(&name)
                    && !held.contains(&name)
                    && constants.contains(&(name, m.result.clone()))
            });
        if again {
            let (name, _) = property(m).unwrap();
            docs.entry(name).or_insert_with(|| m.meta.doc.clone());
        }
        !again
    });
    for o in out {
        if let abi::MemberKind::Const(name, _) = &o.member.kind {
            let doc = &mut o.member.meta.doc;
            if text_of(doc).is_none() {
                let text = docs.remove(name).and_then(|doc| text_of(&doc));
                *doc = Stated::of(doc).onto(&text);
            }
        }
    }
}

/// The member's key, less the declaration path: what must be unique
/// within one declaration.
fn local_key(m: &abi::Member) -> String {
    let (tag, name) = match &m.kind {
        abi::MemberKind::Method(n) => ("", n.as_str()),
        abi::MemberKind::Get(n) => ("get:", n.as_str()),
        abi::MemberKind::Set(n) => ("set:", n.as_str()),
        abi::MemberKind::New(n) => ("new:", n.as_deref().unwrap_or("")),
        abi::MemberKind::Const(n, _) => ("const:", n.as_str()),
    };
    let rest = |p: &abi::Param| if p.rest { "..." } else { "" };
    let params: Vec<String> = (m.params.iter())
        .map(|p| format!("{}{}", rest(p), print_type(&p.ty)))
        .collect();
    format!(
        "{}{tag}{name}({})",
        if m.is_static { "." } else { "#" },
        params.join(",")
    )
}

/// The JS name of `m`, where it's other than its IR name. A method that
/// reads or writes a property names the property, not the method.
fn js_name(m: &abi::Member) -> Option<String> {
    if accesses(m) {
        return None;
    }
    m.meta.attrs.js.iter().find_map(|e| match e {
        abi::JsEntry::Name(n) => Some(n.clone()),
        _ => None,
    })
}

/// The IR name, and the name the convention is applied to: a
/// constructor's is `new`.
fn base_name(m: &abi::Member) -> String {
    match &m.kind {
        abi::MemberKind::Method(n) | abi::MemberKind::Get(n) | abi::MemberKind::Set(n) => {
            js_name(m).unwrap_or_else(|| n.clone())
        }
        abi::MemberKind::New(_) => "new".into(),
        abi::MemberKind::Const(n, _) => n.clone(),
    }
}

/// Whether `m` is a method that reads or writes the property its `@js`
/// names.
fn accesses(m: &abi::Member) -> bool {
    (m.meta.attrs.js.iter()).any(|e| matches!(e, abi::JsEntry::Getter | abi::JsEntry::Setter))
}

pub(crate) fn rename_member(m: &mut abi::Member, to: &str) {
    let original = base_name(m);
    // A property's name is its `@js`'s, and element access has a key in
    // place of one.
    let access = accesses(m) || m.indexing().is_some();
    match &mut m.kind {
        abi::MemberKind::Method(n) if access => *n = names::escape_member(to),
        abi::MemberKind::Method(n) | abi::MemberKind::Get(n) | abi::MemberKind::Set(n) => {
            *n = names::escape_member(to);
            m.meta
                .attrs
                .js
                .retain(|e| !matches!(e, abi::JsEntry::Name(_)));
            let symbol = m
                .meta
                .attrs
                .js
                .iter()
                .any(|e| matches!(e, abi::JsEntry::Symbol(_)));
            if *n != original && !symbol {
                m.meta.attrs.js.insert(0, abi::JsEntry::Name(original));
            }
        }
        // `newWithRequest` is `new withRequest(...)`; the JS call is still
        // `new C(...)`.
        abi::MemberKind::New(n) => {
            *n = match to.strip_prefix("new") {
                Some("") | None => None,
                Some(rest) => Some(names::camel(rest)),
            }
        }
        // A constant takes no `@js(name = ...)`, so it has no other name.
        abi::MemberKind::Const(..) => {}
    }
}

/// Name every overload of `group` (indices into `overloads`, the first
/// being the primary) by the constant-expansion convention.
fn rename_group(overloads: &mut [Overload], group: &[usize]) {
    let base = base_name(&overloads[group[0]].member);
    // A tagged parameter names its overload like a constant.
    let tags: Vec<Vec<Option<abi::Literal>>> = group
        .iter()
        .map(|&i| {
            overloads[i]
                .slots
                .iter()
                .map(|s| match s {
                    Slot::Param { tag: Some(t), .. } => Some(abi::Literal::Str(t.clone())),
                    _ => None,
                })
                .collect()
        })
        .collect();
    let sigs: Vec<Vec<naming::Slot<'_>>> = group
        .iter()
        .zip(&tags)
        .map(|(&i, tags)| {
            overloads[i]
                .slots
                .iter()
                .zip(tags)
                .flat_map(|(s, tag)| match (s, tag) {
                    (Slot::Param { name, .. }, Some(value)) => {
                        vec![naming::Slot::Const { name, value }]
                    }
                    // A group shares one key, so no position is retyped
                    // but a setter's `value`, which names nothing.
                    (Slot::Param { name, ty, rest, .. }, None) => vec![naming::Slot::Param {
                        name,
                        ty,
                        rest: *rest,
                        dictionary: false,
                    }],
                    (Slot::Const { name, value }, _) => vec![naming::Slot::Const { name, value }],
                })
                .collect()
        })
        .collect();
    let names = naming::variant_names(&base, &sigs);
    for (&i, name) in group.iter().zip(names) {
        rename_member(&mut overloads[i].member, &name);
    }
}

/// A type constructed through more than one source, its own constructors
/// or a value's, names the later sources' constructors after their values
/// (`@js(new = Wrap2) new wrap2(...)`).
pub(crate) fn name_constructs(overloads: &mut [Overload]) {
    let mut first = None;
    for o in overloads {
        let m = &mut o.member;
        let abi::MemberKind::New(name) = &mut m.kind else {
            continue;
        };
        let source = m.meta.attrs.js.new_value().cloned();
        match (&first, &source) {
            (None, _) => first = Some(source),
            (Some(f), Some(p)) if *f != source && name.is_none() => {
                *name = Some(names::escape_member(&names::camel(
                    p.segments.last().unwrap(),
                )));
            }
            _ => {}
        }
    }
}

/// Rename overloads whose keys collide, only on conflict (IR.md §7).
/// Identical overloads are one import. Each set of colliding overloads is
/// named by the constant-expansion convention; anything a rename makes
/// collide again is numbered.
pub(crate) fn resolve_conflicts(overloads: &mut Vec<Overload>, diagnostics: &mut Vec<String>) {
    let mut seen: Vec<Overload> = Vec::new();
    for o in std::mem::take(overloads) {
        if !seen.iter().any(|s| same_overload(&s.member, &o.member)) {
            seen.push(o);
        }
    }
    // TypeScript resolves a call to its first matching overload, so a later
    // one making the same call, differing only in its result, is
    // unreachable: an omitted trailing options object, say.
    let mut reachable: Vec<Overload> = Vec::new();
    for o in seen {
        if !reachable.iter().any(|r| same_call(r, &o)) {
            reachable.push(o);
        }
    }
    *overloads = reachable;
    // Element access keyed as a method is yields the name, whichever is
    // declared first: `at` beside the method is `atIndex` (IR.md §6).
    let all = |overloads: &[Overload]| -> Vec<String> {
        overloads.iter().map(|o| local_key(&o.member)).collect()
    };
    let called = |o: &Overload| o.member.indexing().is_none();
    let methods: Vec<String> = all(overloads)
        .into_iter()
        .zip(overloads.iter())
        .filter_map(|(key, o)| called(o).then_some(key))
        .collect();
    for i in 0..overloads.len() {
        let m = &overloads[i].member;
        if called(&overloads[i]) || !methods.contains(&local_key(m)) {
            continue;
        }
        let taken = all(overloads);
        let to = names::unique(&format!("{}Index", base_name(m)), |n| {
            let mut probe = m.clone();
            rename_member(&mut probe, n);
            taken.contains(&local_key(&probe))
        });
        // Its other keys follow it, the variants of one callable.
        let (from, access, is_static) = (base_name(m).to_string(), m.indexing(), m.is_static);
        for j in 0..overloads.len() {
            let o = &overloads[j].member;
            if o.indexing() != access || o.is_static != is_static || base_name(o) != from {
                continue;
            }
            let mut renamed = o.clone();
            rename_member(&mut renamed, &to);
            if j == i || !all(overloads).contains(&local_key(&renamed)) {
                overloads[j].member = renamed;
            }
        }
    }
    let keys: Vec<String> = all(overloads);
    let mut done = vec![false; overloads.len()];
    for i in 0..overloads.len() {
        if done[i] {
            continue;
        }
        let group: Vec<usize> = (i..overloads.len())
            .filter(|&j| keys[j] == keys[i])
            .collect();
        for &j in &group {
            done[j] = true;
        }
        if group.len() > 1 {
            rename_group(overloads, &group);
        }
    }
    let mut taken: Vec<String> = Vec::new();
    for o in overloads.iter_mut() {
        let key = local_key(&o.member);
        if taken.contains(&key) {
            let base = base_name(&o.member);
            let to = names::unique(&base, |n| {
                let mut probe = o.member.clone();
                rename_member(&mut probe, n);
                taken.contains(&local_key(&probe))
            });
            diagnostics.push(format!(
                "overloads of `{base}` collide; one is renamed `{to}`"
            ));
            rename_member(&mut o.member, &to);
        }
        taken.push(local_key(&o.member));
    }
}

/// Overloads making the same JS call: one key, one argument template and
/// the same tags.
fn same_call(a: &Overload, b: &Overload) -> bool {
    let args = |m: &abi::Member| {
        m.meta
            .attrs
            .js
            .iter()
            .filter(|e| matches!(e, abi::JsEntry::Args(_)))
            .cloned()
            .collect::<Vec<_>>()
    };
    let tags = |o: &Overload| {
        o.slots
            .iter()
            .map(|s| match s {
                Slot::Param { tag, .. } => tag.clone(),
                Slot::Const { .. } => None,
            })
            .collect::<Vec<_>>()
    };
    let symbol = |m: &abi::Member| {
        m.meta
            .attrs
            .js
            .iter()
            .find(|e| matches!(e, abi::JsEntry::Symbol(_)))
            .cloned()
    };
    local_key(&a.member) == local_key(&b.member)
        && js_name(&a.member) == js_name(&b.member)
        && symbol(&a.member) == symbol(&b.member)
        && args(&a.member) == args(&b.member)
        && tags(a) == tags(b)
        && accesses(&a.member) == accesses(&b.member)
        && a.member.indexing() == b.member.indexing()
}

/// `t` with its type arguments at `args` left open, as `any`.
fn open_args(t: &TypeRef, args: &[usize]) -> TypeRef {
    let (inner, empties) = match t.split_empties() {
        Some((inner, n)) => (inner, Some(n)),
        None => (t.clone(), None),
    };
    let inner = match inner {
        TypeRef::Reference {
            segments,
            generic_args,
        } => TypeRef::Reference {
            segments,
            generic_args: generic_args
                .into_iter()
                .enumerate()
                .map(|(i, a)| match args.contains(&i) {
                    true => TypeRef::Any,
                    false => a,
                })
                .collect(),
        },
        other => other,
    };
    match empties {
        Some(n) => inner.with_empties(n),
        None => inner,
    }
}

/// The string literals a parameter type passes as type arguments, which
/// tell otherwise-equal overloads apart.
fn type_arg_tag(t: &TypeRef) -> Option<String> {
    let t = t.split_empties().map_or_else(|| t.clone(), |(t, _)| t);
    let TypeRef::Reference { generic_args, .. } = &t else {
        return None;
    };
    let lits: Vec<&str> = generic_args
        .iter()
        .filter_map(|a| match a {
            TypeRef::StringLiteral(s) => Some(s.as_str()),
            _ => None,
        })
        .collect();
    (!lits.is_empty()).then(|| lits.join("-"))
}

/// Overloads that are the same import: equal but for the doc.
pub(crate) fn same_overload(a: &abi::Member, b: &abi::Member) -> bool {
    let strip = |m: &abi::Member| {
        let mut m = m.clone();
        m.meta.doc = None;
        m
    };
    strip(a) == strip(b)
}

fn literal(t: &TypeRef) -> Option<abi::Literal> {
    match t {
        TypeRef::StringLiteral(s) => Some(abi::Literal::Str(s.clone())),
        TypeRef::BooleanLiteral(b) => Some(abi::Literal::Bool(*b)),
        TypeRef::NumberLiteral(n, _) if n.fract() == 0.0 && n.abs() < 9e15 => {
            Some(abi::Literal::Int(*n as i64))
        }
        _ => None,
    }
}

/// The `instance` of a discriminated union, which reads as one dictionary
/// (IR.md §4): an alternative of each branch, by the literal each
/// discriminator has there. None past four branches.
fn union_instance(d: &DiscriminatedUnionDecl) -> Option<abi::JsEntry> {
    let mut alts: Vec<abi::InstancePred> = Vec::new();
    for branch in &d.branches {
        let props: Vec<(String, abi::Holds)> = d
            .discriminators
            .iter()
            .filter(|name| ts_gen_abi::text::is_ident(name))
            .take(4)
            .map(|name| {
                branch.iter().find_map(|m| match m {
                    Member::Getter(g) if g.js_name == *name && !g.optional => {
                        Some((name.clone(), abi::Holds::Lit(literal(&g.type_ref)?)))
                    }
                    _ => None,
                })
            })
            .collect::<Option<_>>()?;
        let alt = abi::InstancePred { of: None, props };
        if !alts.contains(&alt) {
            alts.push(alt);
        }
    }
    let tests = !alts.is_empty() && alts.iter().all(|a| !a.props.is_empty());
    (tests && alts.len() <= 4).then_some(abi::JsEntry::Instance(alts))
}

/// What an interface's `instance` is made of (IR.md §4).
struct InterfaceTest {
    /// The parent it names, by its place in `extends`.
    of: Option<usize>,
    /// The properties of a literal type it declares, each `===` one of
    /// its literals.
    literals: Vec<(String, Vec<abi::Literal>)>,
    /// The required properties it adds, each tested for being there.
    added: Vec<String>,
}

/// The properties of an interface that tell its values from another
/// object's: each required one typed by string, boolean or integer
/// literals, with those literals, where they make few alternatives.
fn literal_props(i: &InterfaceDecl) -> Vec<(String, Vec<abi::Literal>)> {
    let mut props: Vec<(String, Vec<abi::Literal>)> = i
        .members
        .iter()
        .filter_map(|m| match m {
            Member::Getter(g) if !g.optional && ts_gen_abi::text::is_ident(&g.js_name) => {
                let literals: Option<Vec<abi::Literal>> = match &g.type_ref {
                    TypeRef::Union(u) => u.members().iter().map(literal).collect(),
                    t => literal(t).map(|l| vec![l]),
                };
                Some((g.js_name.clone(), literals?))
            }
            _ => None,
        })
        .collect();
    // More alternatives than these are no test to write out.
    if props.iter().map(|(_, ls)| ls.len()).product::<usize>() > 4 {
        props.retain(|(_, ls)| ls.len() == 1);
    }
    // An interface of constants isn't told apart by all of them: a tag
    // is a string before it is a boolean or a number.
    if props.len() > 4 {
        props.sort_by_key(|(_, ls)| match ls[0] {
            abi::Literal::Str(_) => 0,
            abi::Literal::Bool(_) => 1,
            _ => 2,
        });
        props.truncate(4);
    }
    props
}

/// The JS names of the instance members the `with` lib class `name`
/// declares or inherits, into `out`.
fn lib_members(libs: &[abi::Ir], name: &str, depth: usize, out: &mut HashSet<String>) {
    fn find<'a>(items: &'a [abi::Decl], path: &[&str]) -> Option<&'a abi::Class> {
        let (first, rest) = path.split_first()?;
        items.iter().find_map(|d| match d {
            abi::Decl::Class(c) if rest.is_empty() && c.name == *first => Some(c),
            abi::Decl::Namespace(n) if !rest.is_empty() && n.name == *first => find(&n.items, rest),
            _ => None,
        })
    }
    let path: Vec<&str> = name.split('.').collect();
    let Some(class) = libs.iter().find_map(|lib| find(&lib.items, &path)) else {
        return;
    };
    for m in class.members.iter().filter(|m| !m.is_static) {
        let name = m.meta.attrs.js.rename().or(m.kind.name());
        out.extend(name.map(String::from));
    }
    if depth < 16 {
        for parent in &class.extends {
            lib_members(libs, &parent.path.segments.join("."), depth + 1, out);
        }
    }
}

/// The members every standard error has.
const ERROR_MEMBERS: &[&str] = &["name", "message", "stack", "cause"];

/// The error classes every JS host has, declared or not.
const STANDARD_ERRORS: &[&str] = &[
    "Error",
    "AggregateError",
    "EvalError",
    "RangeError",
    "ReferenceError",
    "SyntaxError",
    "TypeError",
    "URIError",
];
