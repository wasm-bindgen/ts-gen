//! Type lowering: TypeScript types to IR types.
//!
//! Unions are read off as [`Leaf`]s, through aliases, so a parameter can
//! expand them into overloads ([`super::callables`]) and any other position
//! can join them into one type: `T?`, `T?!`, or an enum.

use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use ts_gen_abi::ir as abi;
use ts_gen_abi::resolve::Location;
use ts_gen_abi::text::print_type;

use super::{names, LitParam, Lowerer, Place, Stating};
use crate::context::TypeId;
use crate::ir::{FunctionSig, TypeAliasDecl, TypeKind, TypeParam, TypeRef};
use crate::parse::scope::{Binding, ScopeId};

/// Where a type is read, and what it reads against.
#[derive(Clone)]
pub(crate) struct Tcx {
    pub scope: ScopeId,
    /// Where the use is: paths print relative to it, and enums synthesized
    /// for it are emitted here.
    pub place: Place,
    /// The name of the use, which a synthesized enum is named by: a
    /// property, callable or parameter.
    pub anchor: String,
    /// What of its owner the use is.
    pub site: Site,
    /// The enclosing type, which TS `this` names.
    pub this: Option<abi::Type>,
    /// An alias's parameters, bound to their lowered arguments.
    pub subst: Rc<HashMap<String, abi::Type>>,
    /// The aliases being expanded, which a recursive alias reaches again.
    pub aliases: Rc<Vec<TypeId>>,
    /// The JS name of the enclosing class or interface, for config that
    /// names members (`Owner.member.param`).
    pub owner: Option<String>,
    /// The enclosing class's or interface's name in the IR, at `place`.
    pub decl: Option<String>,
    /// Inside an export, whose values come from JS.
    pub export: bool,
    /// In a union of `bigint` with other values (a comparator's
    /// `number | bigint`), where `bigint` is no typed array element.
    pub mixed: bool,
    /// A type argument, which holds no `buffer`: its two classes stay an
    /// enum there.
    pub arg: bool,
    /// A `{@slice view}` parameter, whose `buffer` is written by arm
    /// beside its view.
    pub view: bool,
}

/// What a use is of the declaration holding it.
#[derive(Clone)]
pub(crate) enum Site {
    /// A property, a variable, or a callable as a whole.
    Value,
    /// A setter's value.
    Set,
    /// A parameter of the callable named.
    Param(String),
    /// A callable's result.
    Result,
}

impl Tcx {
    /// Where the use is, for diagnostics: `Owner.Anchor`.
    pub fn location(&self) -> String {
        match &self.owner {
            Some(o) if names::pascal(o) != self.anchor => format!("`{o}.{}`", self.anchor),
            _ => format!("`{}`", self.anchor),
        }
    }

    pub fn new(scope: ScopeId, place: &Place, anchor: &str) -> Tcx {
        Tcx {
            scope,
            place: place.clone(),
            anchor: names::pascal(anchor),
            site: Site::Value,
            this: None,
            subst: Rc::default(),
            aliases: Rc::default(),
            owner: None,
            decl: None,
            export: false,
            mixed: false,
            arg: false,
            view: false,
        }
    }

    /// A type argument of the use.
    pub fn arg(&self) -> Tcx {
        Tcx {
            arg: true,
            ..self.clone()
        }
    }

    /// A use in the class or interface `owner`, named `decl` in the IR.
    pub fn owned(scope: ScopeId, place: &Place, owner: &str, decl: &str) -> Tcx {
        Tcx {
            owner: Some(owner.to_string()),
            decl: Some(decl.to_string()),
            ..Tcx::new(scope, place, owner)
        }
    }

    /// The enclosing class or interface, else the container the use is
    /// declared in.
    pub fn declared(&self) -> Location {
        Location {
            module: self.place.module.clone(),
            path: self.place.ns.iter().chain(&self.decl).cloned().collect(),
        }
    }

    pub fn at(&self, scope: ScopeId) -> Tcx {
        Tcx {
            scope,
            ..self.clone()
        }
    }

    pub fn anchored(&self, anchor: &str) -> Tcx {
        Tcx {
            anchor: names::pascal(anchor),
            ..self.clone()
        }
    }

    /// Whether the use is an import's parameter or setter value, which a
    /// union alias whose typed arrays [pair](pairs_beside_array) is written
    /// out for.
    pub fn written_out(&self) -> bool {
        !self.export && matches!(self.site, Site::Param(_) | Site::Set)
    }

    /// The value of the setter this is.
    pub fn set(&self) -> Tcx {
        Tcx {
            site: Site::Set,
            ..self.clone()
        }
    }

    /// The parameter `name` of the callable this is.
    pub fn param(&self, name: &str) -> Tcx {
        Tcx {
            anchor: names::pascal(name),
            site: Site::Param(self.anchor.clone()),
            ..self.clone()
        }
    }

    /// The result of the callable this is.
    pub fn returned(&self) -> Tcx {
        Tcx {
            site: Site::Result,
            ..self.clone()
        }
    }

    /// The names an enum synthesized for the use tries, in order: its
    /// owner and its own name, then with the member between them. A
    /// result is `<Member>Return`.
    fn use_names(&self) -> Vec<String> {
        let owner = self
            .owner
            .as_ref()
            .map(|o| names::pascal(o))
            .unwrap_or_default();
        let anchor = &self.anchor;
        match &self.site {
            Site::Value | Site::Set => vec![format!("{owner}{anchor}")],
            Site::Param(member) if owner.is_empty() => vec![format!("{member}{anchor}")],
            Site::Param(member) => vec![
                format!("{owner}{anchor}"),
                format!("{owner}{member}{anchor}"),
            ],
            Site::Result => vec![format!("{owner}{anchor}Return")],
        }
    }
}

/// One member of a union, as written or reached through aliases.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Leaf {
    Ty(abi::Type),
    /// `any` / `unknown`: every value, null and undefined included.
    Top,
    Null,
    Undefined,
    Str(String),
    Num(f64),
    Bool(bool),
}

/// A union's leaves, sorted by what positions do with them.
#[derive(Clone, Default, Debug)]
pub(crate) struct Leaves {
    pub top: bool,
    pub null: bool,
    pub undefined: bool,
    /// Value types, in order and deduplicated; the literals are folded in
    /// (a lone string literal is a `str` here only once it's the whole
    /// union, see [`Lowerer::join`]).
    pub values: Vec<abi::Type>,
    pub strs: Vec<String>,
    pub nums: Vec<f64>,
    pub bools: Vec<bool>,
    /// String literals beside `string`: an open set, whose enum keeps any
    /// other string in a `@fallback Other(Str)` arm. `str` isn't in
    /// `values` then.
    pub open: bool,
    /// The value types and literals in source order, which an enum's arms
    /// and a name spelled from them follow.
    pub order: Vec<Leaf>,
    /// The `ArrayBuffer` and `ArrayBufferView` a `buffer` among `values`
    /// stands for.
    pub handles: Vec<abi::Type>,
}

impl Leaves {
    pub fn of(leaves: Vec<Leaf>) -> Leaves {
        let mut l = Leaves::default();
        for leaf in leaves {
            let written = !matches!(leaf, Leaf::Top | Leaf::Null | Leaf::Undefined);
            if written && !l.order.contains(&leaf) {
                l.order.push(leaf.clone());
            }
            match leaf {
                Leaf::Ty(t) => {
                    if !l.values.contains(&t) {
                        l.values.push(t);
                    }
                }
                Leaf::Top => l.top = true,
                Leaf::Null => l.null = true,
                Leaf::Undefined => l.undefined = true,
                Leaf::Str(s) => {
                    if !l.strs.contains(&s) {
                        l.strs.push(s);
                    }
                }
                Leaf::Num(n) => {
                    if !l.nums.contains(&n) {
                        l.nums.push(n);
                    }
                }
                Leaf::Bool(b) => {
                    if !l.bools.contains(&b) {
                        l.bools.push(b);
                    }
                }
            }
        }
        if !l.strs.is_empty() && l.values.contains(&abi::Type::Str) {
            l.values.retain(|v| *v != abi::Type::Str);
            l.open = true;
        }
        // A literal adds nothing beside its primitive.
        if l.values.contains(&abi::Type::Scalar(abi::Scalar::F64)) {
            l.nums.clear();
        }
        if l.values.contains(&abi::Type::Scalar(abi::Scalar::Bool)) || l.bools.len() == 2 {
            l.bools.clear();
            if !l.values.contains(&abi::Type::Scalar(abi::Scalar::Bool)) {
                l.values.push(abi::Type::Scalar(abi::Scalar::Bool));
            }
        }
        l.fold_buffer();
        l
    }

    /// `ArrayBuffer` and `ArrayBufferView` together are a `buffer`,
    /// whatever else the union holds (IR.md §3).
    fn fold_buffer(&mut self) {
        let class = |name: &str| {
            self.values.iter().position(|v| {
                matches!(v, abi::Type::Named(r)
                    if r.path.segments.last().is_some_and(|n| n == name))
            })
        };
        let (Some(a), Some(b)) = (class("ArrayBuffer"), class("ArrayBufferView")) else {
            return;
        };
        self.handles = vec![self.values[a].clone(), self.values[b].clone()];
        // One `buffer` for the two and for an alias of them, where the
        // first is written.
        let handles = &self.handles;
        let first = |t: &mut abi::Type, folded: &mut bool| {
            if *t != abi::Type::Buffer && !handles.contains(t) {
                return true;
            }
            *t = abi::Type::Buffer;
            !std::mem::replace(folded, true)
        };
        let (mut value, mut written) = (false, false);
        self.values.retain_mut(|t| first(t, &mut value));
        self.order.retain_mut(|leaf| match leaf {
            Leaf::Ty(t) => first(t, &mut written),
            _ => true,
        });
    }

    /// The arms of the union's enum, as written: each literal it keeps and
    /// each value type where it's first written, a literal that widens as
    /// its primitive. A literal beside its primitive isn't an arm.
    fn arms(&self) -> Vec<Leaf> {
        let mut out: Vec<Leaf> = Vec::new();
        for leaf in &self.order {
            let arm = match leaf {
                Leaf::Num(_) => Leaf::Ty(abi::Type::Scalar(abi::Scalar::F64)),
                Leaf::Bool(_) => Leaf::Ty(abi::Type::Scalar(abi::Scalar::Bool)),
                leaf => leaf.clone(),
            };
            if arm != *leaf && self.order.contains(&arm) {
                continue;
            }
            let kept = match &arm {
                Leaf::Ty(t) => self.values.contains(t),
                Leaf::Str(s) => self.strs.contains(s),
                _ => false,
            };
            if kept && !out.contains(&arm) {
                out.push(arm);
            }
        }
        debug_assert_eq!(out.len(), self.values.len() + self.strs.len());
        out
    }

    /// Whether the union is a `buffer` and nothing else.
    fn buffer_only(&self) -> bool {
        self.values == [abi::Type::Buffer]
            && self.strs.is_empty()
            && self.nums.is_empty()
            && self.bools.is_empty()
            && !self.open
    }

    /// The `buffer` as the two classes it folded.
    fn unfold_buffer(&mut self) {
        let handles = std::mem::take(&mut self.handles);
        self.values = std::mem::take(&mut self.values)
            .into_iter()
            .flat_map(|t| match t {
                abi::Type::Buffer => handles.clone(),
                t => vec![t],
            })
            .collect();
        self.order = std::mem::take(&mut self.order)
            .into_iter()
            .flat_map(|leaf| match leaf {
                Leaf::Ty(abi::Type::Buffer) => handles.iter().cloned().map(Leaf::Ty).collect(),
                leaf => vec![leaf],
            })
            .collect();
    }
}

/// A union alias read whole, which names the enum it becomes.
#[derive(Clone)]
pub(crate) struct Named {
    pub name: String,
    pub place: Place,
    /// The alias, when one names it.
    pub id: Option<TypeId>,
    /// Named for a union utility's spelling (`Exclude<V, string[]>`), which
    /// another over other members can share.
    pub utility: bool,
}

impl Named {
    pub(crate) fn key(&self) -> String {
        format!("alias:{:?}:{}", self.place, self.name)
    }

    /// The key of the enum it names over `members`: a utility's spelling
    /// over other members is another enum.
    pub(crate) fn key_of(&self, members: &impl std::fmt::Debug) -> String {
        match self.utility {
            true => format!("{}:{members:?}", self.key()),
            false => self.key(),
        }
    }
}

/// How a joined union reads.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Read {
    /// A member's own result: `null` and `undefined` stay distinct (`T?!`)
    /// under `--strict-nullable`, and a lone `null` asks for `T!`.
    Result,
    /// Anywhere else: one absence.
    Inner,
}

const INTERFACE_BUILTINS: &[&str] = &[
    "ArrayBufferView",
    "ArrayLike",
    "AsyncGenerator",
    "AsyncIterable",
    "AsyncIterableIterator",
    "AsyncIterator",
    "Generator",
    "Iterable",
    "IterableIterator",
    "Iterator",
    "IteratorNext",
];

impl Lowerer<'_> {
    /// `t` in a position that holds one type.
    pub(crate) fn ty(&mut self, t: &TypeRef, cx: &Tcx) -> abi::Type {
        use abi::Type as T;
        match t {
            TypeRef::Boolean => T::Scalar(abi::Scalar::Bool),
            TypeRef::Number => T::Scalar(abi::Scalar::F64),
            TypeRef::String => T::Str,
            TypeRef::BooleanLiteral(_) => self.widened(t, T::Scalar(abi::Scalar::Bool), cx),
            TypeRef::NumberLiteral(_) => self.widened(t, T::Scalar(abi::Scalar::F64), cx),
            TypeRef::StringLiteral(_) | TypeRef::Template { .. } => self.widened(t, T::Str, cx),
            TypeRef::AbiScalar(s) => T::Scalar(abi_scalar(*s)),
            // A 64-bit typed array's elements are its element type, not
            // the unbounded `bigint` the lib spells them as.
            TypeRef::BigInt => match cx
                .owner
                .as_deref()
                .map(|o| o.trim_end_matches("Constructor"))
            {
                Some(o @ ("BigInt64Array" | "BigUint64Array")) if !cx.mixed => {
                    T::Scalar(typed_array_scalar(o).unwrap())
                }
                _ => T::BigInt,
            },
            TypeRef::Void | TypeRef::Undefined | TypeRef::Never => T::Unit,
            TypeRef::Null => {
                self.warn(format!(
                    "{}: `null` alone reads as an absent `Any`",
                    cx.location()
                ));
                T::Nullable(Box::new(T::Any), false)
            }
            TypeRef::Any | TypeRef::Unknown => T::Any,
            // An interface, so the bridge tests for a non-null object.
            TypeRef::Object => self.stub("Object", Vec::new(), abi::ClassKind::Interface, cx),
            TypeRef::Symbol => self.stub("Symbol", Vec::new(), abi::ClassKind::Class, cx),
            TypeRef::ArrayBufferView => {
                self.stub("ArrayBufferView", Vec::new(), abi::ClassKind::Interface, cx)
            }
            TypeRef::TypedSlice(e, _) => T::Vec(Box::new(T::Scalar(
                abi::Scalar::from_name(e.rust()).unwrap_or(abi::Scalar::U8),
            ))),
            TypeRef::Array(e) => T::Array(Box::new(self.inner(e, cx))),
            TypeRef::Tuple(items) if items.is_empty() => {
                self.warn(format!(
                    "{}: an empty tuple type reads as `Any`",
                    cx.location()
                ));
                T::Any
            }
            TypeRef::Tuple(items) => T::Tuple(items.iter().map(|i| self.inner(i, cx)).collect()),
            TypeRef::Union(_) | TypeRef::PropertyKey => self.join_type(t, cx, Read::Inner).0,
            TypeRef::Intersection(items) => self.intersection(items, cx),
            TypeRef::Function(sig) => T::Fn(Box::new(self.fn_type(sig, cx))),
            TypeRef::Reference { .. } if self.assoc_type(t, cx).is_some() => {
                self.assoc_type(t, cx).unwrap()
            }
            TypeRef::Reference {
                segments,
                generic_args,
            } => self.reference(segments, generic_args, cx),
            TypeRef::Unresolved(s) if s == "this" => cx.this.clone().unwrap_or(T::Any),
            TypeRef::IndexedAccess(o, i) if self.key_index(o, i) => {
                let m = self.ty(o, cx);
                let k = match &**i {
                    TypeRef::StringLiteral(s) => T::Lit(abi::Literal::Str(s.clone())),
                    i => self.ty(i, cx),
                };
                T::Index(Box::new(m), Box::new(k))
            }
            other => {
                self.warn(format!(
                    "{}: `{}` has no IR type and reads as `Any`",
                    cx.location(),
                    other.format_ts()
                ));
                T::Any
            }
        }
    }

    /// A literal type read as the primitive it's a value of.
    fn widened(&mut self, t: &TypeRef, to: abi::Type, cx: &Tcx) -> abi::Type {
        self.warn(format!(
            "{}: the literal type `{}` widens to `{}`",
            cx.location(),
            t.format_ts(),
            print_type(&to)
        ));
        to
    }

    /// `t` inside another type: never `unit`.
    pub(crate) fn inner(&mut self, t: &TypeRef, cx: &Tcx) -> abi::Type {
        match self.ty(t, cx) {
            abi::Type::Unit => {
                if matches!(t, TypeRef::Undefined | TypeRef::Void | TypeRef::Never) {
                    self.warn(format!(
                        "{}: `{}` inside another type reads as `Any?`",
                        cx.location(),
                        t.format_ts()
                    ));
                }
                abi::Type::Nullable(Box::new(abi::Type::Any), false)
            }
            t => t,
        }
    }

    /// A member result: `Promise<T>` is `future<T>`, and a union joins with
    /// [`Read::Result`]. The flag asks for `T!`.
    pub(crate) fn result(&mut self, t: &TypeRef, cx: &Tcx, optional: bool) -> (abi::Type, bool) {
        let t = if optional {
            TypeRef::union([t.clone(), TypeRef::Undefined])
        } else {
            t.clone()
        };
        let (ty, js_null) = self.join_type(&t, cx, Read::Result);
        // The `?` is the member's, which `any` keeps as any type does.
        let ty = match ty {
            abi::Type::Any if optional => abi::Type::optional(ty, false),
            ty => ty,
        };
        // A future resolving to `null` alone reads it at the member, as a
        // sync result does.
        let js_null = js_null
            || matches!(ty, abi::Type::Future(..))
                && t.as_promise_inner().is_some_and(|inner| {
                    let mut leaves = Vec::new();
                    self.leaves(inner, cx, &mut leaves);
                    let has = |leaf: Leaf| leaves.iter().any(|(l, _)| *l == leaf);
                    has(Leaf::Null) && !has(Leaf::Undefined)
                });
        (ty, js_null)
    }

    /// A [`result`](Self::result) nested in another type, which carries its
    /// own `!`.
    fn nulled(&mut self, t: &TypeRef, cx: &Tcx) -> abi::Type {
        match self.result(t, cx, false) {
            (t, true) => super::callables::with_null(t),
            (t, false) => t,
        }
    }

    /// The leaves of `t`, through unions and aliases.
    pub(crate) fn leaves(&mut self, t: &TypeRef, cx: &Tcx, out: &mut Vec<(Leaf, Tcx)>) {
        self.leaves_as(t, cx, false, out)
    }

    /// The leaves of a parameter or a setter's value. An import's
    /// parameter is written, so also through a nested union alias whose
    /// typed arrays [pair](pairs_beside_array): it is written as the union
    /// written out.
    pub(crate) fn arm_leaves(&mut self, t: &TypeRef, cx: &Tcx, out: &mut Vec<(Leaf, Tcx)>) {
        self.leaves_as(t, cx, cx.written_out(), out)
    }

    fn leaves_as(&mut self, t: &TypeRef, cx: &Tcx, written: bool, out: &mut Vec<(Leaf, Tcx)>) {
        match t {
            TypeRef::Union(u) => {
                for m in u.members() {
                    match self.nested_alias(m, cx, written) {
                        Some(ls) => out.extend(ls.into_iter().map(|l| (l, cx.clone()))),
                        None => self.leaves_as(m, cx, written, out),
                    }
                }
            }
            TypeRef::PropertyKey => {
                for m in [TypeRef::String, TypeRef::Number, TypeRef::Symbol] {
                    self.leaves(&m, cx, out);
                }
            }
            TypeRef::Null => out.push((Leaf::Null, cx.clone())),
            TypeRef::Undefined | TypeRef::Void => out.push((Leaf::Undefined, cx.clone())),
            TypeRef::Never => {}
            TypeRef::Any | TypeRef::Unknown => out.push((Leaf::Top, cx.clone())),
            TypeRef::StringLiteral(s) => out.push((Leaf::Str(s.clone()), cx.clone())),
            TypeRef::NumberLiteral(n) => out.push((Leaf::Num(*n), cx.clone())),
            TypeRef::BooleanLiteral(b) => out.push((Leaf::Bool(*b), cx.clone())),
            TypeRef::Reference {
                segments,
                generic_args,
            } if self.utility(segments).is_some() => {
                self.utility_leaves(segments, generic_args, cx, written, out)
            }
            TypeRef::Reference { segments, .. }
                if self
                    .resolve_id(segments, cx)
                    .is_some_and(|id| self.keeps_alias(id)) =>
            {
                let t = self.ty(t, cx);
                out.push((Leaf::Ty(t), cx.clone()));
            }
            TypeRef::Reference {
                segments,
                generic_args,
            } => match self.alias(segments, generic_args, cx) {
                Some((target, acx)) => self.leaves_as(&target, &acx, written, out),
                None => {
                    let t = self.ty(t, cx);
                    match written.then(|| self.lib_leaves(&t, cx)).flatten() {
                        Some(ls) => out.extend(ls.into_iter().map(|l| (l, cx.clone()))),
                        None => out.push((Leaf::Ty(t), cx.clone())),
                    }
                }
            },
            _ => {
                let t = self.ty(t, cx);
                out.push((Leaf::Ty(t), cx.clone()));
            }
        }
    }

    /// The enum of a union alias `m` names as an arm of a larger union, which
    /// nests whole (IR.md §8), and the alias's `null` and `undefined`, which
    /// join the parent's. A literal alias's literals join the parent's own
    /// instead, and a `written` one whose typed arrays pair doesn't nest.
    fn nested_alias(&mut self, m: &TypeRef, cx: &Tcx, written: bool) -> Option<Vec<Leaf>> {
        let TypeRef::Reference {
            segments,
            generic_args,
        } = m
        else {
            return None;
        };
        if self.utility(segments).is_some() {
            return None;
        }
        self.union_alias_name(segments, generic_args, cx)?;
        let mut raw = Vec::new();
        self.leaves_as(m, cx, written, &mut raw);
        if !raw
            .iter()
            .any(|(l, _)| matches!(l, Leaf::Ty(_) | Leaf::Top))
        {
            return None;
        }
        if written {
            let leaves = raw.iter().map(|(l, _)| l.clone()).collect();
            if pairs_beside_array(&Leaves::of(leaves).values) {
                self.name_written_out(m, cx);
                return None;
            }
        }
        let mut t = self.join_type(m, cx, Read::Inner).0;
        while let abi::Type::Nullable(inner, _) = t {
            t = *inner;
        }
        let empties = raw
            .into_iter()
            .map(|(l, _)| l)
            .filter(|l| matches!(l, Leaf::Null | Leaf::Undefined));
        Some(std::iter::once(Leaf::Ty(t)).chain(empties).collect())
    }

    /// Declares the enum of the union alias `t` that a write reads
    /// through: the alias is still declared, for a read to name, and for
    /// an input against a lib of it.
    pub(crate) fn name_written_out(&mut self, t: &TypeRef, cx: &Tcx) {
        self.join_type(t, cx, Read::Inner);
    }

    /// The leaves of the `with` lib enum `t` names, where the lib wrote its
    /// alias out ([`pairs_beside_array`]): the input writes it out too.
    fn lib_leaves(&mut self, t: &abi::Type, cx: &Tcx) -> Option<Vec<Leaf>> {
        let abi::Type::Named(r) = t else {
            return None;
        };
        if !self.is_lib_enum(t, &cx.place) {
            return None;
        }
        let mut leaves = self.lib_written.get(&r.path.segments.join("."))?.clone();
        for leaf in &mut leaves {
            let Leaf::Ty(t) = leaf else { continue };
            t.walk(&mut |t| {
                let abi::Type::Named(r) = t else { return };
                if let Some((lib, ..)) = self.lib_types.get(&r.path.segments.join(".")) {
                    self.with_used.insert(lib.clone());
                }
            });
            *t = self.lib_type(t, &cx.place);
        }
        Some(leaves)
    }

    /// A `with` lib's type, its paths rooted, as the input names it at
    /// `from`.
    fn lib_type(&self, t: &abi::Type, from: &Place) -> abi::Type {
        t.map(&|t| match t {
            abi::Type::Named(r) => Some(abi::Type::Named(abi::TypeRef {
                path: self.global_path(r.path.segments.clone(), from),
                args: r.args.iter().map(|a| self.lib_type(a, from)).collect(),
            })),
            _ => None,
        })
    }

    /// The lib union utility `segments` names, unless the input declares
    /// its own.
    fn utility(&self, segments: &[String]) -> Option<&'static str> {
        let name = match segments {
            [n] if n == "Exclude" => "Exclude",
            [n] if n == "Extract" => "Extract",
            [n] if n == "NonNullable" => "NonNullable",
            _ => return None,
        };
        let declared = self
            .gctx
            .scopes
            .resolve(self.module.global_scope, name)
            .is_some_and(|id| !self.gctx.builtin_type_ids.contains(&id));
        (!declared).then_some(name)
    }

    /// `Exclude`, `Extract` and `NonNullable` over leaves, with string
    /// enums read as their literals.
    fn utility_leaves(
        &mut self,
        segments: &[String],
        args: &[TypeRef],
        cx: &Tcx,
        written: bool,
        out: &mut Vec<(Leaf, Tcx)>,
    ) {
        let flat = |this: &mut Self, t: Option<&TypeRef>| -> Vec<Leaf> {
            let mut raw = Vec::new();
            if let Some(t) = t {
                this.leaves_as(t, cx, written, &mut raw);
            }
            raw.into_iter()
                .flat_map(|(l, _)| match &l {
                    Leaf::Ty(t) => match this.literal_set(t, &cx.place) {
                        Some(set) => set.into_iter().map(Leaf::Str).collect(),
                        None => vec![l],
                    },
                    _ => vec![l],
                })
                .collect()
        };
        let base = flat(self, args.first());
        let kept: Vec<Leaf> = match self.utility(segments) {
            Some("NonNullable") => base
                .into_iter()
                .filter(|l| !matches!(l, Leaf::Null | Leaf::Undefined))
                .collect(),
            Some(u) => {
                let other = flat(self, args.get(1));
                base.into_iter()
                    .filter(|l| other.contains(l) == (u == "Extract"))
                    .collect()
            }
            None => base,
        };
        out.extend(kept.into_iter().map(|l| (l, cx.clone())));
    }

    /// The name of an evaluated type: `Exclude<TimeUnit, "hour">` is
    /// `ExcludeTimeUnitHour`.
    fn evaluated_name(t: &TypeRef) -> String {
        match t {
            TypeRef::Reference {
                segments,
                generic_args,
            } => {
                let mut out = segments.last().cloned().unwrap_or_default();
                for a in generic_args {
                    out.push_str(&Self::evaluated_name(a));
                }
                out
            }
            TypeRef::StringLiteral(s) => names::pascal(s),
            TypeRef::Array(e) => format!("{}Array", Self::evaluated_name(e)),
            TypeRef::Union(u) => u
                .members()
                .iter()
                .map(Self::evaluated_name)
                .collect::<Vec<_>>()
                .join("Or"),
            other => names::pascal(&other.format_ts()),
        }
    }

    /// The name an application of a lib union utility reads as, which no
    /// alias declares.
    pub(crate) fn evaluated(&self, t: &TypeRef, cx: &Tcx) -> Option<Named> {
        let TypeRef::Reference { segments, .. } = t else {
            return None;
        };
        self.utility(segments).map(|_| Named {
            name: Self::evaluated_name(t),
            place: cx.place.clone(),
            id: None,
            utility: true,
        })
    }

    /// The name of the enum `t` is, read or written: a union alias's, also
    /// beside `null`, or a union utility's.
    pub(crate) fn union_name(&mut self, t: &TypeRef, cx: &Tcx) -> Option<Named> {
        match t {
            TypeRef::Reference {
                segments,
                generic_args,
            } => self
                .evaluated(t, cx)
                .or_else(|| self.union_alias_name(segments, generic_args, cx)),
            TypeRef::Union(u) => self.nullable_alias_name(u.members(), cx),
            _ => None,
        }
    }

    /// `t` as one type. A union alias read whole is its own enum, named
    /// after it.
    pub(crate) fn join_type(&mut self, t: &TypeRef, cx: &Tcx, read: Read) -> (abi::Type, bool) {
        if let Some(value) = self.assoc_type(t, cx) {
            let (null, undefined) = super::assoc::absent(t);
            let l = Leaves {
                null,
                undefined,
                ..Leaves::default()
            };
            return self.absent(value, &l, read);
        }
        let named = self.union_name(t, cx);
        // A union alias's enum reads at the alias, then is named from here.
        let mut acx = match &named {
            Some(n) => Tcx {
                place: n.place.clone(),
                ..cx.clone()
            },
            None => cx.clone(),
        };
        if let TypeRef::Union(u) = t {
            let values = || {
                u.members()
                    .iter()
                    .filter(|m| !matches!(m, TypeRef::Null | TypeRef::Undefined))
            };
            acx.mixed |=
                values().any(|m| *m == TypeRef::BigInt) && values().any(|m| *m != TypeRef::BigInt);
        }
        let mut raw = Vec::new();
        self.leaves(t, &acx, &mut raw);
        let leaves = Leaves::of(raw.into_iter().map(|(l, _)| l).collect());
        let key = named.as_ref().map(Named::key);
        let (mut ty, js_null) = self.join(leaves, &acx, read, named);
        if let Some(key) = key.filter(|_| acx.place != cx.place) {
            if let (Some(there), Some(here)) = (
                self.synth_ref(&key, &acx.place),
                self.synth_ref(&key, &cx.place),
            ) {
                repath(&mut ty, &there, &here);
            }
        }
        (ty, js_null)
    }

    /// The union alias a union of it with `null` or `undefined` names.
    pub(crate) fn nullable_alias_name(&mut self, members: &[TypeRef], cx: &Tcx) -> Option<Named> {
        let rest: Vec<&TypeRef> = members
            .iter()
            .filter(|m| !matches!(m, TypeRef::Null | TypeRef::Undefined))
            .collect();
        if let [t] = rest.as_slice() {
            if let Some(n) = self.evaluated(t, cx) {
                return Some(n);
            }
        }
        let mut named = rest.iter().filter_map(|m| match m {
            TypeRef::Reference {
                segments,
                generic_args,
            } => Some((m, segments, generic_args)),
            _ => None,
        });
        let (alias, segments, args) = named.next()?;
        let n = self.union_alias_name(segments, args, cx)?;
        if rest.len() == 1 {
            return Some(n);
        }
        // `WorkflowTimeoutDuration | number` is the alias when the alias
        // already holds the rest.
        let same = |a: &Leaves, b: &Leaves| {
            a.values == b.values
                && a.strs == b.strs
                && a.nums == b.nums
                && a.bools == b.bools
                && a.open == b.open
        };
        let of = |this: &mut Self, ts: &[&TypeRef]| {
            let mut raw = Vec::new();
            for t in ts {
                this.leaves(t, cx, &mut raw);
            }
            Leaves::of(raw.into_iter().map(|(l, _)| l).collect())
        };
        let whole = of(self, &rest);
        let own = of(self, &[*alias]);
        same(&whole, &own).then_some(n)
    }

    /// Join a union's leaves into one type.
    pub(crate) fn join(
        &mut self,
        mut l: Leaves,
        cx: &Tcx,
        read: Read,
        named: Option<Named>,
    ) -> (abi::Type, bool) {
        use abi::Type as T;
        // `any` holds `null` and `undefined`, so they add nothing to it.
        if l.top {
            return (T::Any, false);
        }
        if cx.arg && l.buffer_only() {
            l.unfold_buffer();
        }
        if !l.nums.is_empty() {
            let only = l.values.is_empty() && l.strs.is_empty() && l.bools.is_empty();
            match only.then(|| int_literals(&l.nums)).flatten() {
                Some(ints) if ints.len() > 1 => {
                    let value = self.int_enum(&ints, cx, named);
                    return self.absent(value, &l, read);
                }
                _ => {
                    let nums: Vec<String> = l.nums.iter().map(f64::to_string).collect();
                    self.warn(format!(
                        "{}: the literal type `{}` widens to `f64`",
                        cx.location(),
                        nums.join(" | ")
                    ));
                    l.values.push(T::Scalar(abi::Scalar::F64));
                }
            }
            l.nums.clear();
        }
        if l.bools.len() == 1 {
            self.warn(format!(
                "{}: the literal type `{}` widens to `bool`",
                cx.location(),
                l.bools[0]
            ));
        }
        for _ in l.bools.drain(..) {
            if !l.values.contains(&T::Scalar(abi::Scalar::Bool)) {
                l.values.push(T::Scalar(abi::Scalar::Bool));
            }
        }
        if l.open {
            let value = self.payload_enum(&l.arms(), true, cx, named);
            return self.absent(value, &l, read);
        }
        if let Some(value) = named.as_ref().and_then(|n| self.named_literal(n, &l, cx)) {
            return self.absent(value, &l, read);
        }
        if let Some(value) = self.merged_literal(&l, cx) {
            return self.absent(value, &l, read);
        }
        let value = match (l.values.len(), l.strs.len()) {
            // Nothing but `undefined` is no result.
            (0, 0) if read == Read::Result && !l.null => return (T::Unit, false),
            (0, 0) => T::Any,
            (1, 0) => l.values.pop().unwrap(),
            (0, 1) => {
                self.warn(format!(
                    "{}: the literal type `{:?}` widens to `str`",
                    cx.location(),
                    l.strs[0]
                ));
                T::Str
            }
            (0, _) => self.literal_enum(&l.strs, cx, named),
            _ => self.payload_enum(&l.arms(), false, cx, named),
        };
        self.absent(value, &l, read)
    }

    /// `value`, made optional by the union's `null` and `undefined`.
    fn absent(&mut self, value: abi::Type, l: &Leaves, read: Read) -> (abi::Type, bool) {
        use abi::Type as T;
        if !(l.null || l.undefined) {
            return (value, false);
        }
        match with_empties(value, l.null, l.undefined, self.opts.strict_nullable) {
            T::Nullable(v, true) if read == Read::Result && !matches!(*v, T::Nullable(..)) => {
                (T::Nullable(v, false), true)
            }
            t => (t, false),
        }
    }

    /// A unit enum over string literals, named for its use and shared by
    /// the uses asking for that name (#194). A union alias over another
    /// literal union alias extends its enum.
    pub(crate) fn literal_enum(
        &mut self,
        strs: &[String],
        cx: &Tcx,
        named: Option<Named>,
    ) -> abi::Type {
        let mut sorted = strs.to_vec();
        sorted.sort();
        let (key, named) = match named {
            Some(n) => (n.key_of(&sorted), n),
            None => self.use_enum("lit", &sorted, cx),
        };
        if let Some(t) = self.synth_ref(&key, &cx.place) {
            return t;
        }
        let bases = self
            .literal_bases(&named, cx)
            .into_iter()
            .map(|(path, _, base_strs)| (path, base_strs))
            .collect();
        self.literal_enum_ext(strs, bases, key, cx, named)
    }

    /// A unit enum over `strs`, extending `bases` (paths from where it's
    /// emitted) for the literals they hold. An unnamed or evaluated set
    /// reuses a named enum with the same literals.
    fn literal_enum_ext(
        &mut self,
        strs: &[String],
        bases: Vec<(abi::Path, Vec<String>)>,
        key: String,
        cx: &Tcx,
        named: Named,
    ) -> abi::Type {
        if let Some(t) = self.synth_ref(&key, &cx.place) {
            return t;
        }
        if named.id.is_none() {
            if let Some(t) = self.lib_literal(strs, &cx.place) {
                return t;
            }
            if let Some(t) = self.same_literals(strs, &cx.place) {
                return t;
            }
        }
        let mut extends = Vec::new();
        let mut inherited: Vec<String> = Vec::new();
        // Arm names are unique across a hierarchy, so a base sharing a
        // literal with an earlier one isn't extended. The bases' indices are
        // numbered apart once every enum is lowered.
        for (path, base_strs) in bases {
            if base_strs.iter().any(|s| inherited.contains(s)) || extends.contains(&path) {
                continue;
            }
            extends.push(path);
            inherited.extend(base_strs);
        }
        let mut arms: Vec<abi::Arm> = Vec::new();
        for s in strs.iter().filter(|s| !inherited.contains(s)) {
            push_literal(&mut arms, s);
        }
        let t = self.synth_enum(key.clone(), arms, extends, None, cx, Some(named));
        if let Some((place, name)) = self.synth.get(&key).cloned() {
            let mut full = place.ns.clone();
            full.push(name);
            self.literals.insert((place.module, full), strs.to_vec());
        }
        t
    }

    /// A `with` lib's enum holding exactly `strs`, from `from`.
    fn lib_literal(&mut self, strs: &[String], from: &Place) -> Option<abi::Type> {
        let mut want = strs.to_vec();
        want.sort();
        want.dedup();
        let (lib, path, _) = self
            .lib_literals
            .iter()
            .find(|(_, _, have)| *have == want)?
            .clone();
        if !self.with_used.contains(&lib) && self.lacks(|| format!("the lib `{lib}`")) {
            return None;
        }
        self.with_used.insert(lib);
        Some(abi::Type::Named(abi::TypeRef {
            path: self.global_path(path.split('.').map(String::from).collect(), from),
            args: Vec::new(),
        }))
    }

    /// A named enum already holding exactly `strs`, from `from`.
    fn same_literals(&mut self, strs: &[String], from: &Place) -> Option<abi::Type> {
        let mut want = strs.to_vec();
        want.sort();
        want.dedup();
        let mut found: Vec<&(Option<String>, Vec<String>)> = self
            .literals
            .iter()
            .filter(|(k, _)| !self.anonymous.contains(*k))
            .filter(|(_, have)| {
                let mut have = (*have).clone();
                have.sort();
                have.dedup();
                have == want
            })
            .map(|(k, _)| k)
            .collect();
        found.sort();
        let (module, full) = found.first().copied()?.clone();
        self.pull((module.clone(), full.clone()));
        let (name, ns) = full.split_last()?;
        let place = Place {
            module: module.clone(),
            ns: ns.to_vec(),
        };
        Some(abi::Type::Named(abi::TypeRef {
            path: self.path_to(&place, name, from),
            args: Vec::new(),
        }))
    }

    /// The literals of the string enum `t` names, read at `from`.
    pub(crate) fn literal_set(&self, t: &abi::Type, from: &Place) -> Option<Vec<String>> {
        let key = self.type_key(t, from)?;
        self.literals.get(&key).cloned()
    }

    /// The full path of the declaration `t` names, read at `from`.
    pub(crate) fn type_key(
        &self,
        t: &abi::Type,
        from: &Place,
    ) -> Option<(Option<String>, Vec<String>)> {
        let abi::Type::Named(r) = t else {
            return None;
        };
        self.path_key(&r.path, from)
    }

    /// The full path of the declaration `p` names, read at `from`.
    fn path_key(&self, p: &abi::Path, from: &Place) -> Option<(Option<String>, Vec<String>)> {
        let key = match &p.base {
            abi::Base::Lexical => {
                return self
                    .resolves(&p.segments, from)
                    .filter(|k| self.declared.contains(k))
            }
            abi::Base::Root | abi::Base::Lib(_, None) => (None, p.segments.clone()),
            abi::Base::Module(spec) | abi::Base::Lib(_, Some(spec)) => {
                (Some(spec.clone()), p.segments.clone())
            }
        };
        self.declared.contains(&key).then_some(key)
    }

    /// `t`, read at `from`, as it's spelled at `to`.
    pub(crate) fn rebase(&self, t: &abi::Type, from: &Place, to: &Place) -> abi::Type {
        match self.type_key(t, from) {
            Some((module, full)) => {
                let (name, ns) = full.split_last().unwrap();
                let place = Place {
                    module,
                    ns: ns.to_vec(),
                };
                abi::Type::Named(abi::TypeRef {
                    path: self.path_to(&place, name, to),
                    args: Vec::new(),
                })
            }
            None => t.clone(),
        }
    }

    /// The literal enums a union alias lists directly, each lowered, with
    /// its path from the alias, its type from `cx`, and its literals.
    fn literal_bases(&mut self, n: &Named, cx: &Tcx) -> Vec<(abi::Path, abi::Type, Vec<String>)> {
        let Some(TypeKind::TypeAlias(alias)) = n.id.map(|id| &self.gctx.get_type(id).kind) else {
            return Vec::new();
        };
        let TypeRef::Union(u) = &alias.target else {
            return Vec::new();
        };
        let members: Vec<TypeRef> = u.members().to_vec();
        let acx = Tcx {
            scope: alias.body_scope,
            ..cx.clone()
        };
        let there = Tcx {
            place: n.place.clone(),
            ..acx.clone()
        };
        let mut out = Vec::new();
        for m in &members {
            let TypeRef::Reference {
                segments,
                generic_args,
            } = m
            else {
                continue;
            };
            if let Some(TypeKind::StringEnum(e)) = self
                .resolve_id(segments, &acx)
                .map(|id| &self.gctx.get_type(id).kind)
            {
                let strs = e.variants.iter().map(|v| v.js_value.clone()).collect();
                if let (abi::Type::Named(r), here) = (self.ty(m, &there), self.ty(m, &acx)) {
                    out.push((r.path, here, strs));
                }
                continue;
            }
            let Some(base) = self.union_alias_name(segments, generic_args, &acx) else {
                continue;
            };
            let mut raw = Vec::new();
            self.leaves(m, &acx, &mut raw);
            let l = Leaves::of(raw.into_iter().map(|(l, _)| l).collect());
            let literal_only = l.values.is_empty()
                && l.nums.is_empty()
                && l.bools.is_empty()
                && !l.top
                && !l.null
                && !l.undefined
                && l.strs.len() > 1;
            if literal_only {
                let here = self.literal_enum(&l.strs, &acx, Some(base.clone()));
                if let Some(abi::Type::Named(r)) = self.synth_ref(&base.key(), &n.place) {
                    out.push((r.path, here, l.strs));
                }
            }
        }
        out
    }

    /// The enum of a union alias whose members are all string literals or
    /// literal enums, which it extends.
    pub(crate) fn named_literal(&mut self, n: &Named, l: &Leaves, cx: &Tcx) -> Option<abi::Type> {
        if l.top || !l.nums.is_empty() || !l.bools.is_empty() || l.values.is_empty() {
            return None;
        }
        let bases = self.literal_bases(n, cx);
        let mut strs = Vec::new();
        for v in &l.values {
            let (_, _, b) = bases.iter().find(|(_, here, _)| here == v)?;
            strs.extend(b.iter().cloned());
        }
        strs.extend(
            l.strs
                .iter()
                .filter(|s| !strs.contains(s))
                .cloned()
                .collect::<Vec<_>>(),
        );
        Some(self.literal_enum(&strs, cx, Some(n.clone())))
    }

    /// The enum of a union of string enums (and literals): every literal,
    /// extending each enum, named after its members (`DateUnitOrTimeUnit`).
    pub(crate) fn merged_literal(&mut self, l: &Leaves, cx: &Tcx) -> Option<abi::Type> {
        if l.top
            || !l.nums.is_empty()
            || !l.bools.is_empty()
            || l.values.len() < 2 && l.strs.is_empty()
        {
            return None;
        }
        if l.values.is_empty() {
            return None;
        }
        let mut bases = Vec::new();
        let mut strs = Vec::new();
        for v in &l.values {
            let set = self.literal_set(v, &cx.place)?;
            let abi::Type::Named(r) = v else { return None };
            strs.extend(
                set.iter()
                    .filter(|s| !strs.contains(*s))
                    .cloned()
                    .collect::<Vec<_>>(),
            );
            bases.push((r.path.clone(), set));
        }
        let mut own = Vec::new();
        for s in &l.strs {
            if !strs.contains(s) {
                strs.push(s.clone());
                own.push(s);
            }
        }
        let stems: Vec<String> = l
            .order
            .iter()
            .filter_map(|leaf| match leaf {
                Leaf::Ty(abi::Type::Named(r)) => r
                    .path
                    .segments
                    .last()
                    .map(|s| names::unescape_type(s).to_string()),
                Leaf::Str(s) if own.contains(&s) => Some(names::pascal(s)),
                _ => None,
            })
            .collect();
        let mut sorted = strs.clone();
        sorted.sort();
        let named = Named {
            name: stems.join("Or"),
            place: cx.place.clone(),
            id: None,
            utility: false,
        };
        let key = format!("lit:{sorted:?}");
        Some(self.literal_enum_ext(&strs, bases, key, cx, named))
    }

    /// A carrier enum over integer literals; any value is legal on its
    /// carrier, so the set stays open.
    pub(crate) fn int_enum(&mut self, ints: &[i64], cx: &Tcx, named: Option<Named>) -> abi::Type {
        let mut sorted = ints.to_vec();
        sorted.sort();
        let (key, named) = match named {
            Some(n) => (n.key_of(&sorted), n),
            None => self.use_enum("int", &sorted, cx),
        };
        if let Some(t) = self.synth_ref(&key, &cx.place) {
            return t;
        }
        let carrier = int_carrier(ints);
        let mut arms: Vec<abi::Arm> = Vec::new();
        for &v in ints {
            let base = if v < 0 {
                format!("Neg{}", v.unsigned_abs())
            } else {
                format!("V{v}")
            };
            let name = names::unique(&base, |n| arms.iter().any(|a| a.name == n));
            arms.push(abi::Arm {
                meta: abi::Meta::default(),
                name,
                payload: Vec::new(),
                value: Some(abi::ArmValue::Int(v)),
            });
        }
        self.synth_enum(key, arms, Vec::new(), Some(carrier), cx, Some(named))
    }

    fn mentions_tparam(&self, t: &abi::Type, cx: &Tcx) -> bool {
        use abi::Type as T;
        match t {
            T::Named(r) => {
                let tparam = matches!(r.path.segments.as_slice(), [n]
                    if matches!(self.gctx.scopes.resolve_binding(cx.scope, n), Some(Binding::TypeParam)));
                tparam || r.args.iter().any(|a| self.mentions_tparam(a, cx))
            }
            T::Vec(e)
            | T::VecBox(e)
            | T::Array(e)
            | T::ArrBox(e)
            | T::Nullable(e, _)
            | T::Future(e, _) => self.mentions_tparam(e, cx),
            T::View { elem, .. } => self.mentions_tparam(elem, cx),
            T::Tuple(ts) | T::TupleBox(ts) => ts.iter().any(|e| self.mentions_tparam(e, cx)),
            T::Fn(f) => {
                f.params.iter().any(|e| self.mentions_tparam(e, cx))
                    || self.mentions_tparam(&f.result, cx)
            }
            _ => false,
        }
    }

    /// A payload enum over a union's `written` literals and value types,
    /// an arm for each in that order, keyed by the member that declares it
    /// (#194). An `open` set ends in `@fallback Other(Str)`, for any other
    /// string; an unnamed one of literals alone is named and shared as a
    /// literal enum is.
    pub(crate) fn payload_enum(
        &mut self,
        written: &[Leaf],
        open: bool,
        cx: &Tcx,
        named: Option<Named>,
    ) -> abi::Type {
        let mut strs: Vec<String> = Vec::new();
        let mut values: Vec<abi::Type> = Vec::new();
        let mut members: Vec<String> = Vec::new();
        for leaf in written {
            match leaf {
                Leaf::Str(s) => strs.push(s.clone()),
                Leaf::Ty(t) => values.push(t.clone()),
                _ => continue,
            }
            members.push(match leaf {
                Leaf::Ty(t) => print_type(t),
                leaf => format!("{leaf:?}"),
            });
        }
        let (strs, values) = (strs.as_slice(), values.as_slice());
        let mut sorted = strs.to_vec();
        sorted.sort();
        let printed: Vec<String> = values.iter().map(print_type).collect();
        let literal_set = open && values.is_empty();
        // One union is one enum per place, wherever it's written, and a
        // written one reuses an alias's of the same members. One whose types
        // all read the same from the root is the root's, which every module
        // reaches.
        let home = match self.rooted(values, &cx.place) {
            true => Place::default(),
            false => cx.place.clone(),
        };
        let kind = if open { "open" } else { "pay" };
        let shape = format!("{kind}:{home:?}:{members:?}");
        let at = Tcx {
            place: home.clone(),
            ..cx.clone()
        };
        let used = named.is_none() && literal_set;
        let (key, named) = match named {
            Some(n) => (n.key_of(&shape), Some(n)),
            None if used => {
                let (key, named) = self.use_enum("open", &sorted, &at);
                (key, Some(named))
            }
            None => (shape.clone(), None),
        };
        if let Some(t) = self.synth_ref(&key, &cx.place) {
            self.anchor(&key, cx);
            return t;
        }
        let unnamed = named.as_ref().is_none_or(|n| n.id.is_none());
        if let Some(k) = (literal_set && unnamed)
            .then(|| self.open_sets.get(&sorted).cloned())
            .flatten()
        {
            if let Some(t) = self.synth_ref(&k, &cx.place) {
                return t;
            }
        }
        // An enum declaration has no type parameters to carry the union's.
        if values.iter().any(|v| self.mentions_tparam(v, cx)) {
            self.warn(format!(
                "{}: a union over type parameters ({}) reads as `Any`",
                cx.location(),
                printed.join(" | ")
            ));
            return abi::Type::Any;
        }
        if self.lacks(|| lacking_enum(named.as_ref())) {
            return abi::Type::Any;
        }
        if literal_set && !used {
            self.open_sets.entry(sorted).or_insert_with(|| key.clone());
        }
        let mut arms: Vec<abi::Arm> = Vec::new();
        for leaf in written {
            let v = match leaf {
                Leaf::Str(s) => {
                    push_literal(&mut arms, s);
                    continue;
                }
                Leaf::Ty(v) => v,
                _ => continue,
            };
            let name = names::unique(&names::arm_name(v), |n| arms.iter().any(|a| a.name == n));
            arms.push(abi::Arm {
                meta: abi::Meta::default(),
                name,
                payload: vec![v.clone()],
                value: None,
            });
        }
        if open {
            let name = names::unique("Other", |n| arms.iter().any(|a| a.name == n));
            arms.push(abi::Arm {
                meta: abi::Meta {
                    attrs: abi::Attrs {
                        fallback: true,
                        ..Default::default()
                    },
                    ..Default::default()
                },
                name,
                payload: vec![abi::Type::StrBox],
                value: None,
            });
        }
        // An inline union of two named members, or one more than one anchor
        // shares, is spelled by its arms (`ArrayBufferOrArrayBufferView`,
        // `FooOrF64`), which no one use's anchor does.
        let spelling = Some(
            arms.iter()
                .filter(|a| !a.meta.attrs.fallback)
                .map(|a| a.name.as_str())
                .collect::<Vec<_>>()
                .join("Or"),
        )
        .filter(|n| n.len() <= 32);
        let two_named = strs.is_empty()
            && values.len() == 2
            && values
                .iter()
                .all(|v| matches!(v, abi::Type::Named(r) if r.args.is_empty()));
        let spelled = (named.is_none() && two_named)
            .then(|| spelling.clone())
            .flatten()
            .map(|name| Named {
                name,
                place: home.clone(),
                id: None,
                utility: false,
            });
        if named.is_none() && spelled.is_none() {
            self.made.insert(key.clone(), self.anchors.len());
            self.anchors.push(super::Shared {
                anchors: HashSet::new(),
                spelled: spelling.unwrap_or_default(),
                key: key.clone(),
            });
            self.anchor(&key, cx);
        }
        let reg = named.as_ref().is_some_and(|n| n.place == home) && !literal_set;
        self.synth_enum(key.clone(), arms, Vec::new(), None, &at, named.or(spelled));
        if reg && !self.synth.contains_key(&shape) {
            if let Some(entry) = self.synth.get(&key).cloned() {
                self.synth.insert(shape, entry);
            }
        }
        self.synth_ref(&key, &cx.place).unwrap()
    }

    /// Whether every type `values` name reads the same from the root as from
    /// `from`.
    fn rooted(&self, values: &[abi::Type], from: &Place) -> bool {
        let root = Place::default();
        let mut ok = true;
        for v in values {
            v.walk(&mut |t| {
                if let abi::Type::Named(r) = t {
                    ok &= self.path_key(&r.path, from) == self.path_key(&r.path, &root);
                }
            });
        }
        ok
    }

    /// The key and name of the enum synthesized for the literals `set`
    /// used at `cx`, where it's emitted: the first of the use's names
    /// that's free or already names an enum of the same literals, else
    /// the last numbered.
    fn use_enum(&mut self, kind: &str, set: &impl std::fmt::Debug, cx: &Tcx) -> (String, Named) {
        let names: Vec<String> = cx
            .use_names()
            .iter()
            .map(|n| names::escape_type(n))
            .collect();
        let key = |n: &str| format!("{kind}:{:?}:{n}:{set:?}", cx.place);
        let taken = |n: &str| self.taken.contains(n);
        let (key, name) = match names
            .iter()
            .find(|n| self.synth.contains_key(&key(n)) || !taken(n))
        {
            Some(n) => (key(n), n.clone()),
            None => {
                let last = names.last().unwrap();
                (key(last), names::unique(last, taken))
            }
        };
        if !self.synth.contains_key(&key) && self.stating.is_none() {
            let mut full = cx.place.ns.clone();
            full.push(name.clone());
            self.anonymous.insert((cx.place.module.clone(), full));
        }
        let named = Named {
            name,
            place: cx.place.clone(),
            id: None,
            utility: false,
        };
        (key, named)
    }

    fn anchor(&mut self, key: &str, cx: &Tcx) {
        // An alias's own type isn't a use: it leaves the enum its name.
        if self.stating.is_some() {
            return;
        }
        if let Some(&i) = self.made.get(key) {
            self.anchors[i]
                .anchors
                .insert((cx.owner.clone(), cx.anchor.clone()));
        }
    }

    fn synth_enum(
        &mut self,
        key: String,
        arms: Vec<abi::Arm>,
        extends: Vec<abi::Path>,
        carrier: Option<abi::Scalar>,
        cx: &Tcx,
        named: Option<Named>,
    ) -> abi::Type {
        if self.lacks(|| lacking_enum(named.as_ref())) {
            return abi::Type::Any;
        }
        // A use's enum that another already named takes its owner's name
        // before a number, as `<Owner><Anchor>Kind`.
        let alias = named.is_some();
        let aliased = named.as_ref().is_some_and(|n| n.id.is_some());
        // An alias's own name is the source's. The name of one of its
        // instantiations (`<Alias><Args>`) is made up.
        let sources = named.as_ref().is_some_and(|n| {
            n.id.is_some_and(|id| {
                matches!(&self.gctx.get_type(id).kind, TypeKind::TypeAlias(a) if a.name == n.name)
            })
        });
        let (base, owned, place) = match named {
            Some(n) => (n.name, None, n.place),
            None => {
                // `kind: "a" | "b"` is `<Owner>Kind`, not `…KindKind`.
                let kind = |n: String| match n.ends_with("Kind") {
                    true => n,
                    false => n + "Kind",
                };
                let owned = cx.owner.as_ref().map(|o| {
                    let o = names::pascal(o);
                    match o.ends_with(&cx.anchor) || cx.anchor == "Kind" {
                        true => kind(o),
                        false => kind(format!("{o}{}", cx.anchor)),
                    }
                });
                // A one-word anchor (`Value`, `Audio`) is too generic alone,
                // so it keeps its owner.
                let generic = !cx.anchor.chars().skip(1).any(|c| c.is_ascii_uppercase());
                let base = match &owned {
                    Some(o) if generic => o.clone(),
                    _ => kind(cx.anchor.clone()),
                };
                (base, owned, cx.place.clone())
            }
        };
        let base = names::escape_type(&base);
        // A TS name is unique where it's declared, as a declaration's is.
        let declared = |n: &str| {
            let mut path = place.ns.clone();
            path.push(n.to_string());
            self.declared.contains(&(place.module.clone(), path))
        };
        let taken = |n: &str| self.taken.contains(n);
        let name = match owned {
            _ if alias => {
                let name = names::unique(&base, declared);
                if name != base {
                    let mut path = place.ns.clone();
                    path.push(name.clone());
                    let module = place.module.clone();
                    let loc = Location { module, path };
                    self.numbered.insert(loc, base.clone());
                }
                name
            }
            Some(owned) if taken(&base) => {
                let name = names::unique(&names::escape_type(&owned), taken);
                self.qualified.push((base.clone(), name.clone()));
                name
            }
            _ => names::unique(&base, taken),
        };
        self.taken.insert(name.clone());
        let mut full = place.ns.clone();
        full.push(name.clone());
        self.declared.insert((place.module.clone(), full.clone()));
        if arms.iter().any(|a| !a.payload.is_empty()) {
            self.payloads.insert((place.module.clone(), full.clone()));
        }
        if aliased {
            self.alias_enums.insert(Location {
                module: place.module.clone(),
                path: full.clone(),
            });
        }
        if !sources {
            self.made_up.insert((place.module.clone(), full.clone()));
        }
        self.enums.insert((place.module.clone(), full));
        self.container(&place)
            .synth
            .push(abi::Decl::Enum(abi::Enum {
                meta: abi::Meta::default(),
                name: name.clone(),
                carrier,
                extends,
                arms,
                members: Vec::new(),
            }));
        self.synth.insert(key.clone(), (place, name));
        self.synth_ref(&key, &cx.place).unwrap()
    }

    pub(crate) fn synth_enum_with(
        &mut self,
        key: String,
        arms: Vec<abi::Arm>,
        extends: Vec<abi::Path>,
        cx: &Tcx,
        named: Named,
    ) -> abi::Type {
        self.synth_enum(key, arms, extends, None, cx, Some(named))
    }

    pub(crate) fn synth_ref(&self, key: &str, from: &Place) -> Option<abi::Type> {
        let (place, name) = self.synth.get(key)?;
        Some(abi::Type::Named(abi::TypeRef {
            path: self.path_to(place, name, from),
            args: Vec::new(),
        }))
    }

    fn intersection(&mut self, items: &[TypeRef], cx: &Tcx) -> abi::Type {
        // `A[] & B[]` is an array of `A & B`.
        let elems: Option<Vec<TypeRef>> = items
            .iter()
            .map(|i| match i {
                TypeRef::Array(e) => Some((**e).clone()),
                _ => None,
            })
            .collect();
        if let Some(elems) = elems.filter(|e| !e.is_empty()) {
            return abi::Type::Array(Box::new(self.intersection(&elems, cx)));
        }
        if let Some(whole) = self.covering_part(items, cx) {
            if let t @ abi::Type::Named(_) = self.ty(whole, cx) {
                return t;
            }
        }
        let spelled = TypeRef::Intersection(items.to_vec()).format_ts();
        for i in items {
            if let t @ abi::Type::Named(_) = self.ty(i, cx) {
                if items.len() > 1 {
                    self.warn(format!(
                        "{}: `{spelled}` reads as `{}` alone",
                        cx.location(),
                        i.format_ts()
                    ));
                }
                return t;
            }
        }
        self.warn(format!(
            "{}: `{spelled}` has no IR type and reads as `Any`",
            cx.location()
        ));
        abi::Type::Any
    }

    /// The part of an intersection that is every other: a class or
    /// interface that is, or extends, each of the rest (`Derived` of
    /// `Base & Derived`).
    fn covering_part<'t>(&self, items: &'t [TypeRef], cx: &Tcx) -> Option<&'t TypeRef> {
        let ids: Vec<TypeId> = items
            .iter()
            .map(|i| match i {
                TypeRef::Reference {
                    segments,
                    generic_args,
                } if generic_args.is_empty() => self.resolve_id(segments, cx),
                _ => None,
            })
            .collect::<Option<_>>()?;
        let whole = ids
            .iter()
            .position(|&id| ids.iter().all(|&part| self.extends_decl(id, part, 0)))?;
        Some(&items[whole])
    }

    /// Whether the declaration `sub` is `sup` or extends it.
    fn extends_decl(&self, sub: TypeId, sup: TypeId, depth: usize) -> bool {
        if sub == sup {
            return true;
        }
        let parents: Vec<&crate::ir::Heritage> = match &self.gctx.get_type(sub).kind {
            TypeKind::Class(c) => c.extends.iter().collect(),
            TypeKind::Interface(i) => i.extends.iter().collect(),
            _ => return false,
        };
        depth < 32
            && parents.iter().any(|h| match &h.type_ref {
                TypeRef::Reference { segments, .. } => self
                    .resolve_id(segments, &Tcx::new(h.scope, &Place::default(), ""))
                    .is_some_and(|parent| self.extends_decl(parent, sup, depth + 1)),
                _ => false,
            })
    }

    pub(crate) fn fn_type(&mut self, sig: &FunctionSig, cx: &Tcx) -> abi::FnType {
        let params = sig
            .params
            .iter()
            .map(|p| {
                let t = self.inner(&p.type_ref, cx);
                if p.variadic {
                    match t {
                        abi::Type::Array(_) => t,
                        t => abi::Type::Array(Box::new(t)),
                    }
                } else if p.optional {
                    with_empties(t, false, true, self.opts.strict_nullable)
                } else {
                    t
                }
            })
            .collect();
        let result = match *sig.return_type {
            TypeRef::Never => abi::Type::Never,
            _ => self.nulled(&sig.return_type, cx),
        };
        abi::FnType {
            params,
            rest: sig.params.last().is_some_and(|p| p.variadic),
            result,
            throws: None,
        }
    }

    /// The alias a reference names, with its target and the context its
    /// target reads in; `None` for anything else, and for an alias that
    /// reaches itself.
    pub(crate) fn alias(
        &mut self,
        segments: &[String],
        args: &[TypeRef],
        cx: &Tcx,
    ) -> Option<(TypeRef, Tcx)> {
        let id = self.resolve_id(segments, cx)?;
        let TypeKind::TypeAlias(alias) = &self.gctx.get_type(id).kind else {
            return None;
        };
        if cx.aliases.contains(&id) {
            self.warn(format!(
                "{}: recursive alias `{}` reads as `Any`",
                cx.location(),
                alias.name
            ));
            return None;
        }
        let alias = alias.clone();
        let subst = self.bind(&alias.type_params, args, alias.body_scope, cx, None);
        let mut aliases = (*cx.aliases).clone();
        aliases.push(id);
        let acx = Tcx {
            scope: alias.body_scope,
            subst: Rc::new(subst),
            aliases: Rc::new(aliases),
            ..cx.clone()
        };
        Some((alias.target, acx))
    }

    /// Whether the IR declares the alias `id`: one of the input's that
    /// isn't a union (an enum) and lowers the same wherever it's used.
    pub(crate) fn keeps_alias(&self, id: TypeId) -> bool {
        self.keeps_alias_at(id, 0)
    }

    fn keeps_alias_at(&self, id: TypeId, depth: usize) -> bool {
        let TypeKind::TypeAlias(alias) = &self.gctx.get_type(id).kind else {
            return false;
        };
        if alias.from_module.is_some()
            || self.gctx.builtin_type_ids.contains(&id)
            || !self.alias_places.contains_key(&id)
        {
            return false;
        }
        // Lowering reads other types' structure, which an alias would
        // hide, but for a function's, which only arm tests and `@once` do.
        let top = matches!(
            &alias.target,
            TypeRef::Function(_) | TypeRef::Reference { .. }
        );
        if !top || !self.plain(&alias.target) {
            return false;
        }
        // An alias of another is kept with it (`type A = B`).
        match &alias.target {
            TypeRef::Reference { segments, .. } => {
                let target = match &segments[..] {
                    [name] => match self.gctx.scopes.resolve_binding(alias.body_scope, name) {
                        Some(Binding::Declared(t)) => Some(t),
                        _ => None,
                    },
                    _ => self
                        .gctx
                        .resolve_path(alias.body_scope, &segments.join(".")),
                };
                match target.map(|t| (t, &self.gctx.get_type(t).kind)) {
                    Some((t, TypeKind::TypeAlias(_))) => {
                        depth < 16 && self.keeps_alias_at(t, depth + 1)
                    }
                    _ => false,
                }
            }
            _ => true,
        }
    }

    /// Whether `o[i]` is an index the IR states (§13): by a key parameter
    /// of the signature being lowered, or by a literal into one that is.
    pub(crate) fn key_index(&self, o: &TypeRef, i: &TypeRef) -> bool {
        match i {
            TypeRef::Reference {
                segments,
                generic_args,
            } => generic_args.is_empty() && matches!(&segments[..], [k] if self.keyed.contains(k)),
            TypeRef::StringLiteral(_) => {
                matches!(o, TypeRef::IndexedAccess(o, i) if self.key_index(o, i))
            }
            _ => false,
        }
    }

    /// [`Self::plain`], but for the indexes the IR states.
    pub(crate) fn keyed_plain(&self, t: &TypeRef) -> bool {
        match t {
            TypeRef::IndexedAccess(o, i) => {
                self.key_index(o, i)
                    && match &**o {
                        TypeRef::IndexedAccess(..) => self.keyed_plain(o),
                        o => self.plain(o),
                    }
            }
            TypeRef::Reference {
                segments,
                generic_args,
            } => {
                self.utility(segments).is_none()
                    && segments.as_slice() != ["this"]
                    && generic_args.iter().all(|a| self.keyed_plain(a))
            }
            TypeRef::Array(t) => self.keyed_plain(t),
            TypeRef::Tuple(ts) => ts.iter().all(|t| self.keyed_plain(t)),
            TypeRef::Union(u) => u.members().iter().all(|t| self.keyed_plain(t)),
            TypeRef::Function(f) => {
                f.params.iter().all(|p| self.keyed_plain(&p.type_ref))
                    && self.keyed_plain(&f.return_type)
            }
            t => self.plain(t),
        }
    }

    /// Whether `m` lowers to a map (§13): a class or an interface, or a
    /// type parameter bounded by one or by a string-keyed `Record`.
    pub(crate) fn is_map(&self, m: &TypeRef, cx: &Tcx) -> bool {
        let TypeRef::Reference {
            segments,
            generic_args,
        } = m
        else {
            return false;
        };
        if !generic_args.iter().all(|a| self.plain(a)) {
            return false;
        }
        let declared = |segments: &[String]| {
            self.resolve_id(segments, cx).is_some_and(|id| {
                matches!(
                    self.gctx.get_type(id).kind,
                    TypeKind::Interface(_) | TypeKind::Class(_)
                )
            })
        };
        if declared(segments) {
            return true;
        }
        let [name] = &segments[..] else { return false };
        let scopes = &self.gctx.scopes;
        if !matches!(
            scopes.resolve_binding(cx.scope, name),
            Some(Binding::TypeParam)
        ) || cx.subst.contains_key(name)
        {
            return false;
        }
        let Some(owner) = scopes.binding_owner(cx.scope, name) else {
            return false;
        };
        let bound = self.gctx.iter_types().find_map(|(_, d)| {
            let (scope, ps) = match &d.kind {
                TypeKind::Class(c) => (c.body_scope, &c.type_params),
                TypeKind::Interface(i) => (i.body_scope, &i.type_params),
                _ => return None,
            };
            (scope == owner).then(|| ps.iter().find(|p| p.name == *name))?
        });
        match bound.and_then(|p| p.constraint.as_ref()) {
            Some(TypeRef::Reference {
                segments,
                generic_args,
            }) => match (segments.as_slice(), generic_args.as_slice()) {
                ([r], [TypeRef::String, v]) if r == "Record" => self.plain(v),
                _ => generic_args.iter().all(|a| self.plain(a)) && declared(segments),
            },
            _ => false,
        }
    }

    /// Whether `t` reads the same wherever it's written: nothing a use
    /// evaluates (`keyof`, `T[K]`, mapped and template types, utilities)
    /// or names for itself (object literals, intersections).
    fn plain(&self, t: &TypeRef) -> bool {
        match t {
            TypeRef::KeyOf(_)
            | TypeRef::IndexedAccess(..)
            | TypeRef::Mapped(_)
            | TypeRef::Template { .. }
            | TypeRef::ObjectLiteral(_)
            | TypeRef::Intersection(_)
            | TypeRef::Unresolved(_)
            | TypeRef::StringLiteral(_)
            | TypeRef::NumberLiteral(_)
            | TypeRef::BooleanLiteral(_) => false,
            TypeRef::Reference {
                segments,
                generic_args,
            } => {
                self.utility(segments).is_none()
                    && segments.as_slice() != ["this"]
                    && generic_args.iter().all(|a| self.plain(a))
            }
            TypeRef::Array(t) => self.plain(t),
            TypeRef::Tuple(ts) => ts.iter().all(|t| self.plain(t)),
            TypeRef::Union(u) => u.members().iter().all(|t| self.plain(t)),
            TypeRef::Function(f) => {
                f.params.iter().all(|p| self.plain(&p.type_ref)) && self.plain(&f.return_type)
            }
            _ => true,
        }
    }

    /// A reference to an alias a use names, declaring it at its first:
    /// its type lowered where the alias is, its parameters open.
    fn kept_alias(&mut self, id: TypeId, args: &[TypeRef], cx: &Tcx) -> Option<abi::Type> {
        if !self.keeps_alias(id) {
            return None;
        }
        let place = self.alias_place(id);
        let name = match self.kept.get(&id) {
            Some(n) => n.clone(),
            // Another alias's own type is the first to name it.
            None if self.stating.is_some() => match self.state_kept(id) {
                Ok(name) => name,
                Err(_) => {
                    let name = self.alias_decl(id).name.clone();
                    self.lacks(|| format!("the alias `{name}`"));
                    return Some(abi::Type::Any);
                }
            },
            None => self.declare_kept(id),
        };
        let args = args.iter().map(|a| self.type_arg(a, false, cx)).collect();
        Some(abi::Type::Named(abi::TypeRef {
            path: self.path_to(&place, &name, &cx.place),
            args,
        }))
    }

    /// Whether `id` is an alias the input writes as one: not the stub of
    /// a re-export (`export { A as B }`), which has no body scope of its
    /// own, or a builtin.
    pub(crate) fn written_alias(&self, id: TypeId) -> bool {
        let decl = self.gctx.get_type(id);
        matches!(&decl.kind, TypeKind::TypeAlias(a)
            if a.from_module.is_none() && a.body_scope != decl.scope_id)
            && !self.gctx.builtin_type_ids.contains(&id)
    }

    /// Whether an alias declared at `key` would take another declaration's
    /// name: one of the IR's there, or a `with` lib's global, which a
    /// global of the IR's shadows.
    fn alias_taken(&self, key: &(Option<String>, Vec<String>)) -> bool {
        self.declared.contains(key)
            || matches!(key, (None, path) if self.lib_types.contains_key(&path.join(".")))
    }

    fn alias_decl(&self, id: TypeId) -> &TypeAliasDecl {
        match &self.gctx.get_type(id).kind {
            TypeKind::TypeAlias(alias) => alias,
            _ => unreachable!("an alias"),
        }
    }

    /// The parameters of an alias's declaration, as written.
    fn alias_tparams(&mut self, ps: &[TypeParam], cx: &Tcx) -> Vec<abi::TypeParam> {
        ps.iter()
            .map(|p| abi::TypeParam {
                name: p.name.clone(),
                bound: None,
                default: p.default.as_ref().map(|d| self.type_arg(d, false, cx)),
            })
            .collect()
    }

    /// The full path the alias `id` is declared at.
    pub(crate) fn alias_key(&self, id: TypeId) -> (Option<String>, Vec<String>) {
        let place = self.alias_place(id);
        let mut full = place.ns;
        full.push(names::escape_type(&self.alias_decl(id).name));
        (place.module, full)
    }

    /// Declare the alias `id`, one that [`Self::keeps_alias`], and return
    /// its IR name.
    fn declare_kept(&mut self, id: TypeId) -> String {
        let alias = self.alias_decl(id).clone();
        let place = self.alias_place(id);
        let doc = names::doc(&self.gctx.get_type(id).doc);
        let name = names::escape_type(&alias.name);
        self.kept.insert(id, name.clone());
        let key = self.alias_key(id);
        self.declared.insert(key.clone());
        self.fn_aliases.insert(key);
        // No name is synthesized once the aliases are stated.
        if self.stating.is_none() {
            self.taken.insert(name.clone());
        }
        let acx = Tcx::new(alias.body_scope, &place, &alias.name);
        let tparams = self.alias_tparams(&alias.type_params, &acx);
        let ty = self.ty(&alias.target, &acx);
        let decl = abi::Alias {
            meta: abi::Meta {
                doc,
                ..abi::Meta::default()
            },
            name: name.clone(),
            tparams,
            ty,
        };
        match &mut self.stating {
            Some(stating) => stating.named.push((id, decl)),
            None => self.container(&place).synth.push(abi::Decl::Alias(decl)),
        }
        name
    }

    /// [`Self::declare_kept`] for an alias no use names, which adds nothing
    /// else to the IR. One whose type would is left out, for the reason in
    /// the `Err`, with the aliases it was the first to name, which may
    /// name it.
    fn state_kept(&mut self, id: TypeId) -> Result<String, String> {
        let alias = self.alias_decl(id);
        let (alias, target) = (alias.name.clone(), alias.target.format_ts());
        if let Some(warning) = self.left_out.get(&id) {
            return Err(warning.clone());
        }
        if self.alias_taken(&self.alias_key(id)) {
            return Err(not_lowered(&alias, "another declaration has its name"));
        }
        let (name, own) = self.stating(|l| l.declare_kept(id));
        match &own.lacks {
            None => {
                self.settle(own);
                Ok(name)
            }
            Some(what) => {
                let why = format!("`{target}` takes {what}, which no use declares");
                self.forget(own);
                Err(not_lowered(&alias, &why))
            }
        }
    }

    /// Keep what a declared alias's own type found: its warnings, and the
    /// function aliases it was the first to name, which are declared with
    /// it, or with the alias whose type named it in turn.
    fn settle(&mut self, own: Stating) {
        if let Some(outer) = &mut self.stating {
            outer.warnings.extend(own.warnings);
            outer.named.extend(own.named);
            return;
        }
        for message in own.warnings {
            self.warn(message);
        }
        for (id, alias) in own.named {
            let place = self.alias_place(id);
            self.container(&place).synth.push(abi::Decl::Alias(alias));
        }
    }

    /// Drop the function aliases an alias with no declaration was the
    /// first to name. Each is stated again in its own turn.
    fn forget(&mut self, own: Stating) {
        for (id, _) in own.named {
            let key = self.alias_key(id);
            self.kept.remove(&id);
            self.declared.remove(&key);
            self.fn_aliases.remove(&key);
        }
    }

    /// Declare the alias `id` (IR.md §3), unless a use did or it's the
    /// enum of a union: its own type, lowered where the alias is with its
    /// parameters open. The declaration is all it adds to the IR, so an
    /// alias whose type takes more is left out instead, with the warning
    /// returned.
    pub(crate) fn declare_alias(&mut self, id: TypeId) -> Option<String> {
        let TypeKind::TypeAlias(alias) = &self.gctx.get_type(id).kind else {
            return None;
        };
        if !self.written_alias(id) || self.kept.contains_key(&id) {
            return None;
        }
        if self.keeps_alias(id) {
            return self.state_kept(id).err();
        }
        if let Some(warning) = self.left_out.get(&id) {
            return Some(warning.clone());
        }
        let alias = alias.clone();
        let place = self.alias_place(id);
        let name = names::escape_type(&alias.name);
        let key = self.alias_key(id);
        let cx = Tcx::new(alias.body_scope, &place, &alias.name);
        // Read as a use reads it, so a union alias names its enum.
        let segments = [alias.name.clone()];
        let args: Vec<TypeRef> = alias
            .type_params
            .iter()
            .map(|p| TypeRef::ident(&p.name))
            .collect();
        let taken = "another declaration has its name";
        if self.resolve_id(&segments, &cx) != Some(id) {
            return Some(not_lowered(&alias.name, taken));
        }
        let ((union, ty, tparams), own) = self.stating(|l| {
            let union = l
                .union_alias_name(&segments, &args, &cx)
                .filter(|n| n.id == Some(id));
            let tparams = l.alias_tparams(&alias.type_params, &cx);
            (union, l.reference(&segments, &args, &cx), tparams)
        });
        let target = alias.target.format_ts();
        let why = match (&union, &own.lacks, &ty) {
            // A union alias is the enum its uses declared, or one for each
            // use's arguments.
            (Some(n), ..) if n.name != alias.name => Some(format!(
                "`{target}` is an enum for each use's type arguments"
            )),
            (Some(n), ..) if self.synth.get(&n.key()) == Some(&(place.clone(), name.clone())) => {
                None
            }
            (_, Some(what), _) => Some(format!("`{target}` takes {what}, which no use declares")),
            (.., abi::Type::Unit) => Some(format!("`{target}` holds no value")),
            (.., abi::Type::Any) if !own.warnings.is_empty() => {
                Some(format!("`{target}` has no IR type"))
            }
            _ if self.alias_taken(&key) => Some(taken.to_string()),
            _ => {
                self.settle(own);
                self.declared.insert(key);
                let doc = names::doc(&self.gctx.get_type(id).doc);
                self.container(&place)
                    .synth
                    .push(abi::Decl::Alias(abi::Alias {
                        meta: abi::Meta {
                            doc,
                            ..abi::Meta::default()
                        },
                        name,
                        tparams,
                        ty,
                    }));
                return None;
            }
        };
        self.forget(own);
        why.map(|why| not_lowered(&alias.name, &why))
    }

    /// A type argument, or a parameter's constraint. A few literals alone
    /// (`RoundingOptions<"year" | "month">`) are named for themselves, as
    /// `YearOrMonth`, not the use. With `one`, for a literal-only
    /// parameter, a literal alone (`RoundingOptions<"hour">`) is an enum
    /// too, as `Hour`, rather than its primitive.
    pub(crate) fn type_arg(&mut self, a: &TypeRef, one: bool, cx: &Tcx) -> abi::Type {
        if let Some(t) = self.void_arg(a, cx) {
            return t;
        }
        let members = match a {
            TypeRef::Union(u) => u.members(),
            a if one => std::slice::from_ref(a),
            _ => &[],
        };
        if !members.is_empty() {
            let strs: Option<Vec<String>> = members
                .iter()
                .map(|m| match m {
                    TypeRef::StringLiteral(s) => Some(s.clone()),
                    _ => None,
                })
                .collect();
            if let Some(strs) = strs.filter(|s| s.len() <= 4) {
                let named = Named {
                    name: strs
                        .iter()
                        .map(|s| names::pascal(s))
                        .collect::<Vec<_>>()
                        .join("Or"),
                    place: cx.place.clone(),
                    id: None,
                    utility: false,
                };
                return self.literal_enum(&strs, cx, Some(named));
            }
        }
        self.inner(a, &cx.arg())
    }

    /// `undefined`, `void` or `never` as a type argument: `unit`, the
    /// unboxed `Unit` (IR.md §3).
    fn void_arg(&mut self, a: &TypeRef, cx: &Tcx) -> Option<abi::Type> {
        match a {
            TypeRef::Undefined | TypeRef::Void => Some(abi::Type::Unit),
            // A type parameter bound to `unit` (`Pair<T, T>` with `T =
            // undefined`) passes it on.
            TypeRef::Reference {
                segments,
                generic_args,
            } if generic_args.is_empty()
                && matches!(&segments[..], [n] if cx.subst.get(n) == Some(&abi::Type::Unit)
                    && matches!(self.gctx.scopes.resolve_binding(cx.scope, n), Some(Binding::TypeParam))) =>
            {
                Some(abi::Type::Unit)
            }
            TypeRef::Never => {
                self.warn(format!(
                    "{}: `never` as a type argument reads as `unit`",
                    cx.location()
                ));
                Some(abi::Type::Unit)
            }
            _ => None,
        }
    }

    /// The name and place of the enum a union alias becomes.
    pub(crate) fn union_alias_name(
        &mut self,
        segments: &[String],
        args: &[TypeRef],
        cx: &Tcx,
    ) -> Option<Named> {
        let mut id = self.resolve_id(segments, cx)?;
        let mut args = args.to_vec();
        let mut cx = cx.clone();
        // `type RetentionDuration = SleepDuration` is `SleepDuration`.
        let mut seen = HashSet::new();
        let alias = loop {
            let TypeKind::TypeAlias(alias) = &self.gctx.get_type(id).kind else {
                return None;
            };
            if !seen.insert(id) || cx.aliases.contains(&id) {
                return None;
            }
            match &alias.target {
                TypeRef::Reference {
                    segments,
                    generic_args,
                } if alias.type_params.is_empty() => {
                    cx = cx.at(alias.body_scope);
                    id = self.resolve_id(segments, &cx)?;
                    args.clone_from(generic_args);
                }
                TypeRef::Union(u) if u.values().len() > 1 => break alias.clone(),
                _ => return None,
            }
        };
        // A generic alias is named for the arguments its union reads, so
        // each instantiation is one enum.
        let target = alias.target.format_ts();
        let used: Vec<&TypeParam> = alias
            .type_params
            .iter()
            .filter(|p| mentions(&target, &p.name))
            .collect();
        let name = if used.is_empty() {
            alias.name.clone()
        } else {
            let given = self.bind(&alias.type_params, &args, alias.body_scope, &cx, None);
            let defaults = self.bind(&alias.type_params, &[], alias.body_scope, &cx, None);
            let spelled: Vec<String> = used
                .iter()
                .filter(|p| given.get(&p.name) != defaults.get(&p.name))
                .map(|p| names::arm_name(&given[&p.name]))
                .collect();
            crate::parse::eval::instance_spelling(&alias.name, &spelled, None)
        };
        Some(Named {
            name,
            place: self.alias_place(id),
            id: Some(id),
            utility: false,
        })
    }

    fn alias_place(&self, id: TypeId) -> Place {
        let decl = self.gctx.get_type(id);
        if let Some(place) = self.alias_places.get(&id) {
            return place.clone();
        }
        let place = Place::of(&decl.module_context);
        // The builtin `Intl.LocalesArgument` keeps its namespace.
        let intl = self
            .gctx
            .scopes
            .get(self.module.global_scope)
            .namespace("Intl");
        match self.gctx.builtin_type_ids.contains(&id) && intl == Some(decl.scope_id) {
            true => place.child("Intl"),
            false => place,
        }
    }

    /// An alias's or declaration's parameters bound to the arguments a use
    /// gives, or their defaults. `decl` names the declaration, whose
    /// literal-only parameters take a literal alone as an enum.
    fn bind(
        &mut self,
        params: &[TypeParam],
        args: &[TypeRef],
        scope: ScopeId,
        cx: &Tcx,
        decl: Option<(&Place, &str)>,
    ) -> HashMap<String, abi::Type> {
        let mut map = (*cx.subst).clone();
        for (i, p) in params.iter().enumerate() {
            let t = match (args.get(i), &p.default) {
                (Some(a), _) => {
                    let one = decl.is_some_and(|(place, name)| {
                        let k = params[..i]
                            .iter()
                            .filter(|p| !self.dropped(p, scope))
                            .count();
                        self.lit_args
                            .contains_key(&(place.clone(), name.to_string(), k))
                    });
                    self.type_arg(a, one, cx)
                }
                // A default may name the parameters before it.
                (None, Some(d)) => {
                    let dcx = Tcx {
                        scope,
                        subst: Rc::new(map.clone()),
                        ..cx.clone()
                    };
                    self.type_arg(d, false, &dcx)
                }
                (None, None) => abi::Type::Any,
            };
            map.insert(p.name.clone(), t);
        }
        map
    }

    pub(crate) fn resolve_id(&self, segments: &[String], cx: &Tcx) -> Option<TypeId> {
        match segments {
            [name] => match self.gctx.scopes.resolve_binding(cx.scope, name)? {
                Binding::Declared(id) => Some(id),
                _ => None,
            },
            _ => self.gctx.resolve_path(cx.scope, &segments.join(".")),
        }
    }

    fn reference(&mut self, segments: &[String], args: &[TypeRef], cx: &Tcx) -> abi::Type {
        if let [name] = segments {
            match self.gctx.scopes.resolve_binding(cx.scope, name) {
                Some(Binding::TypeParam) => {
                    return match cx.subst.get(name) {
                        Some(t) => t.clone(),
                        None => abi::Type::named([name.as_str()]),
                    };
                }
                Some(Binding::Erased(_)) if args.is_empty() && self.keyed.contains(name) => {
                    return abi::Type::named([name.as_str()]);
                }
                Some(Binding::Erased(e)) => return self.ty(&e.type_ref(), cx),
                _ => {}
            }
        }
        if self.utility(segments).is_some() {
            let whole = TypeRef::Reference {
                segments: segments.to_vec(),
                generic_args: args.to_vec(),
            };
            return self.join_type(&whole, cx, Read::Inner).0;
        }
        let Some(id) = self.resolve_id(segments, cx) else {
            return self.lib(&segments.join("."), args, cx);
        };
        let kind = &self.gctx.get_type(id).kind;
        let is_enum = matches!(kind, TypeKind::StringEnum(_) | TypeKind::NumericEnum(_));
        let outside_lib =
            self.opts.lib.is_some() && self.info.contains_key(&id) && !self.is_root(id) && !is_enum;
        if self.gctx.builtin_type_ids.contains(&id) || outside_lib {
            return self.lib(&segments.join("."), args, cx);
        }
        if let (true, Some(info)) = (is_enum, self.info.get(&id)) {
            let mut path = info.place.ns.clone();
            path.push(info.name.clone());
            self.pull((info.place.module.clone(), path));
        }
        let kind = &self.gctx.get_type(id).kind;
        match kind {
            TypeKind::TypeAlias(_) => {
                if self.union_alias_name(segments, args, cx).is_some() {
                    let whole = TypeRef::Reference {
                        segments: segments.to_vec(),
                        generic_args: args.to_vec(),
                    };
                    return self.join_type(&whole, cx, Read::Inner).0;
                }
                if let Some(t) = self.kept_alias(id, args, cx) {
                    return t;
                }
                match self.alias(segments, args, cx) {
                    Some((target, acx)) => self.ty(&target, &acx),
                    None => abi::Type::Any,
                }
            }
            TypeKind::Class(_)
            | TypeKind::Interface(_)
            | TypeKind::DiscriminatedUnion(_)
            | TypeKind::StringEnum(_)
            | TypeKind::NumericEnum(_) => {
                let Some(info) = self.info.get(&id).cloned() else {
                    self.warn(format!(
                        "{}: `{}` is declared outside the input and reads as `Any`",
                        cx.location(),
                        segments.join(".")
                    ));
                    return abi::Type::Any;
                };
                let args = self.decl_args(id, args, cx);
                abi::Type::Named(abi::TypeRef {
                    path: self.path_to(&info.place, &info.name, &cx.place),
                    args,
                })
            }
            _ => {
                self.warn(format!(
                    "{}: `{}` names a value, not a type, and reads as `Any`",
                    cx.location(),
                    segments.join(".")
                ));
                abi::Type::Any
            }
        }
    }

    /// The arguments of a reference to a generic declaration: one per
    /// parameter the IR keeps, an omitted one taking its default (the IR
    /// has none).
    fn decl_args(&mut self, id: TypeId, args: &[TypeRef], cx: &Tcx) -> Vec<abi::Type> {
        let (params, scope) = match &self.gctx.get_type(id).kind {
            TypeKind::Class(c) => (c.type_params.clone(), c.body_scope),
            TypeKind::Interface(i) => (i.type_params.clone(), i.body_scope),
            TypeKind::DiscriminatedUnion(d) => (d.type_params.clone(), d.body_scope),
            _ => return Vec::new(),
        };
        let info = self.info[&id].clone();
        let bound = self.bind(&params, args, scope, cx, Some((&info.place, &info.name)));
        let kept: Vec<&TypeParam> = params.iter().filter(|p| !self.dropped(p, scope)).collect();
        for (k, p) in kept.iter().enumerate() {
            let t = &bound[&p.name];
            let to = (info.place.clone(), info.name.clone(), k);
            if let Some(from) = self.lit_param(t, cx) {
                if self.lit_args.contains_key(&to)
                    && !self.passed.contains(&(from.clone(), to.clone()))
                {
                    self.passed.push((from, to));
                }
                continue;
            }
            if self.literal_set(t, &cx.place).is_some() {
                let t = self.rebase(t, &cx.place, &info.place);
                let new = self
                    .lit_args
                    .get(&to)
                    .is_some_and(|args| !args.contains(&t));
                if new && !self.lacks(|| format!("`{}` of other literals", info.name)) {
                    self.lit_args.entry(to).or_default().push(t);
                }
            }
        }
        kept.iter().map(|p| boxed(bound[&p.name].clone())).collect()
    }

    /// The enclosing declaration's literal-only parameter `t` names.
    pub(crate) fn lit_param(&self, t: &abi::Type, cx: &Tcx) -> Option<LitParam> {
        let Some(abi::Type::Named(this)) = &cx.this else {
            return None;
        };
        let k = this.args.iter().position(|a| a == t)?;
        let key = (cx.place.clone(), this.path.segments.last()?.clone(), k);
        self.lit_args.contains_key(&key).then_some(key)
    }

    /// Whether a type parameter has no IR form: the parse erased it to a
    /// primitive, or a lib root's default stands for it.
    pub(crate) fn dropped(&self, p: &TypeParam, scope: ScopeId) -> bool {
        matches!(
            self.gctx.scopes.resolve_binding(scope, &p.name),
            Some(Binding::Erased(_))
        ) || (self.opts.lib.is_some() && p.default.is_some())
    }

    /// A lib root's defaulted type parameters, bound to their defaults.
    pub(crate) fn defaults(
        &mut self,
        ps: &[TypeParam],
        cx: &Tcx,
    ) -> Rc<HashMap<String, abi::Type>> {
        let mut subst = (*cx.subst).clone();
        if self.opts.lib.is_some() {
            for p in ps {
                if let Some(d) = &p.default {
                    let t = self.inner(d, cx);
                    subst.insert(p.name.clone(), t);
                }
            }
        }
        Rc::new(subst)
    }

    /// A lib type, which the input references but doesn't declare.
    fn lib(&mut self, name: &str, args: &[TypeRef], cx: &Tcx) -> abi::Type {
        match name {
            // The lib's class of bigints is the box of `bigint`.
            "BigInt" => abi::Type::BigIntBox,
            _ if self
                .opts
                .provides
                .classes
                .iter()
                .any(|c| c.decl.name == name) =>
            {
                abi::Type::Named(abi::TypeRef {
                    path: self.global_path(vec![name.to_string()], &cx.place),
                    args: Vec::new(),
                })
            }
            "Promise" | "PromiseLike" => {
                let inner = match args.first() {
                    Some(TypeRef::Never) => abi::Type::Never,
                    Some(a) => self.nulled(a, cx),
                    None => abi::Type::Unit,
                };
                abi::Type::Future(Box::new(inner), abi::Path::err())
            }
            "Object" => abi::Type::Any,
            "Record" => self.record(args, cx),
            "ArrayBufferLike" => self.reference(&["ArrayBuffer".to_string()], &[], cx),
            "Array" | "ReadonlyArray" => match args.first() {
                Some(a) => abi::Type::Array(Box::new(self.inner(a, cx))),
                None => abi::Type::Array(Box::new(abi::Type::Any)),
            },
            // The buffer type parameter is the TS lib's, with nothing to cross.
            _ if typed_array_scalar(name).is_some() => {
                self.stub(name, Vec::new(), abi::ClassKind::Class, cx)
            }
            _ if name.contains('.') && !self.lib_types.contains_key(name) => {
                self.warn(format!(
                    "{}: lib type `{name}` reads as `Any`",
                    cx.location()
                ));
                abi::Type::Any
            }
            _ => {
                let args = args
                    .iter()
                    .map(|a| {
                        boxed(
                            self.void_arg(a, cx)
                                .unwrap_or_else(|| self.inner(a, &cx.arg())),
                        )
                    })
                    .collect();
                // A lib's own interfaces outside its roots stay interfaces.
                let declared = self.resolve_id(&[name.to_string()], cx);
                let declared_interface = self.opts.lib.is_some()
                    && declared.is_some_and(|id| {
                        matches!(self.gctx.get_type(id).kind, TypeKind::Interface(_))
                    });
                let kind = if INTERFACE_BUILTINS.contains(&name) || declared_interface {
                    abi::ClassKind::Interface
                } else {
                    abi::ClassKind::Class
                };
                self.stub(name, args, kind, cx)
            }
        }
    }

    /// `Record<K, V>`: a lib interface of `@js(index)` access, keyed by
    /// string unless `K` is `number`.
    fn record(&mut self, args: &[TypeRef], cx: &Tcx) -> abi::Type {
        let name = match args.first() {
            Some(TypeRef::Number) => "NumberRecord",
            _ => "Record",
        };
        let value = match args.get(1) {
            Some(v) => self.inner(v, &cx.arg()),
            None => abi::Type::Any,
        };
        if !self.records.contains(name) && self.lacks(|| format!("the lib type `{name}`")) {
            return abi::Type::Any;
        }
        self.taken.insert(name.to_string());
        self.declared.insert((None, vec![name.to_string()]));
        self.records.insert(name);
        abi::Type::Named(abi::TypeRef {
            path: self.global_path(vec![name.to_string()], &cx.place),
            args: vec![boxed(value)],
        })
    }

    fn stub(
        &mut self,
        name: &str,
        mut args: Vec<abi::Type>,
        kind: abi::ClassKind,
        cx: &Tcx,
    ) -> abi::Type {
        if let Some((lib, arity, _)) = self.lib_types.get(name).cloned() {
            if !self.with_used.contains(&lib) && self.lacks(|| format!("the lib `{lib}`")) {
                return abi::Type::Any;
            }
            self.with_used.insert(lib);
            args.resize(arity, abi::Type::Any);
            return abi::Type::Named(abi::TypeRef {
                path: self.global_path(name.split('.').map(String::from).collect(), &cx.place),
                args,
            });
        }
        let arity = args.len();
        let stubbed = self.stubs.get(name).is_some_and(|(_, a)| *a >= arity);
        if !stubbed && self.lacks(|| format!("the lib type `{name}`")) {
            return abi::Type::Any;
        }
        let entry = self.stubs.entry(name.to_string()).or_insert((kind, arity));
        entry.1 = entry.1.max(arity);
        self.taken.insert(name.to_string());
        self.declared.insert((None, vec![name.to_string()]));
        abi::Type::Named(abi::TypeRef {
            path: self.global_path(vec![name.to_string()], &cx.place),
            args,
        })
    }

    /// The global `segs`, rooted where a declaration of the input shadows it.
    fn global_path(&self, segs: Vec<String>, from: &Place) -> abi::Path {
        match self.resolves(&segs, from) {
            Some(key) if key != (None, segs.clone()) => abi::Path::rooted(segs),
            _ => abi::Path::new(segs),
        }
    }

    /// The shortest path to `name` at `place` that resolves to it from
    /// `from`, else one based at its module block or the root (IR.md §4).
    pub(crate) fn path_to(&self, place: &Place, name: &str, from: &Place) -> abi::Path {
        let mut path = self.path_to_ts(place, name, from);
        let n = path.segments.len();
        for s in &mut path.segments[..n - 1] {
            *s = names::escape_type(s);
        }
        path
    }

    /// [`Lowerer::path_to`], with namespaces by their TypeScript names.
    fn path_to_ts(&self, place: &Place, name: &str, from: &Place) -> abi::Path {
        let mut full = place.ns.clone();
        full.push(name.to_string());
        let target = (place.module.clone(), full.clone());
        for start in (0..full.len()).rev() {
            if self.resolves(&full[start..], from).as_ref() == Some(&target) {
                return abi::Path::new(full[start..].to_vec());
            }
        }
        match &place.module {
            Some(spec) => abi::Path::in_module(spec, full),
            None => abi::Path::rooted(full),
        }
    }

    /// Whether `t`, read at `from`, names an interface, which the bridge
    /// tests for as any non-null object.
    fn is_interface(&self, t: &abi::Type, from: &Place) -> bool {
        let abi::Type::Named(r) = t else {
            return false;
        };
        if let Some((_, _, kind)) = self.lib_types.get(&r.path.segments.join(".")) {
            return *kind == Some(abi::ClassKind::Interface);
        }
        if let [name] = r.path.segments.as_slice() {
            if let Some((kind, _)) = self.stubs.get(name) {
                return *kind == abi::ClassKind::Interface;
            }
        }
        self.type_key(t, from).is_some_and(|k| {
            !self.classes.contains(&k) && !self.enums.contains(&k) && !self.fn_aliases.contains(&k)
        })
    }

    /// Whether `t`, read at `from`, is a function type, through aliases.
    pub(crate) fn is_fn(&self, t: &abi::Type, from: &Place) -> bool {
        matches!(t, abi::Type::Fn(_))
            || self
                .type_key(t, from)
                .is_some_and(|k| self.fn_aliases.contains(&k))
    }

    /// Whether the bridge can tell apart incoming values of the union with
    /// leaves `l` by its arm tests (IR.md §8), in order.
    pub(crate) fn discriminable(&self, l: &Leaves, cx: &Tcx) -> bool {
        use abi::Type as T;
        let mut tests: Vec<String> = Vec::new();
        if !l.strs.is_empty() {
            tests.push("string".into());
        }
        if !l.nums.is_empty() {
            tests.push("number".into());
        }
        if !l.bools.is_empty() {
            tests.push("boolean".into());
        }
        let mut object = false;
        for v in &l.values {
            let test = match v {
                T::Str | T::StrBox => "string".to_string(),
                T::Scalar(abi::Scalar::Bool) | T::ScalarBox(abi::Scalar::Bool) => "boolean".into(),
                T::Scalar(abi::Scalar::I64 | abi::Scalar::U64)
                | T::ScalarBox(abi::Scalar::I64 | abi::Scalar::U64)
                | T::BigInt
                | T::BigIntBox => "bigint".into(),
                T::Scalar(_) | T::ScalarBox(_) => "number".into(),
                T::Array(_) | T::Tuple(_) => "array".into(),
                T::Fn(_) => "function".into(),
                _ if self.is_fn(v, &cx.place) => "function".into(),
                T::Future(..) => "thenable".into(),
                T::Vec(e) => format!("vec {}", print_type(e)),
                // A `buffer` takes any view, so it comes after every other
                // object arm, as the interface it folded did.
                T::Buffer => {
                    if object {
                        return false;
                    }
                    object = true;
                    continue;
                }
                // A nested enum's literals or payloads may be anything.
                _ if self.is_enum(v, &cx.place) || self.is_lib_enum(v, &cx.place) => return false,
                // An interface takes any object, so it comes after every
                // other object arm.
                _ if self.is_interface(v, &cx.place) => {
                    if object {
                        return false;
                    }
                    object = true;
                    continue;
                }
                T::Named(r) if !object => format!("class {:?}", r.path.segments),
                _ => return false,
            };
            if tests.contains(&test) {
                return false;
            }
            tests.push(test);
        }
        true
    }

    /// Whether `t`, read at `from`, names an enum.
    pub(crate) fn is_enum(&self, t: &abi::Type, from: &Place) -> bool {
        self.type_key(t, from)
            .is_some_and(|k| self.enums.contains(&k))
    }

    /// Whether `t`, read at `from`, names a `with` lib's enum.
    fn is_lib_enum(&self, t: &abi::Type, from: &Place) -> bool {
        let abi::Type::Named(r) = t else {
            return false;
        };
        let lib = self.lib_types.get(&r.path.segments.join("."));
        self.type_key(t, from).is_none() && lib.is_some_and(|(_, _, kind)| kind.is_none())
    }

    /// Whether `t`, read at `from`, names an enum with no payload arm.
    pub(crate) fn is_unit_enum(&self, t: &abi::Type, from: &Place) -> bool {
        self.type_key(t, from)
            .is_some_and(|k| self.enums.contains(&k) && !self.payloads.contains(&k))
    }

    fn resolves(&self, segs: &[String], from: &Place) -> Option<(Option<String>, Vec<String>)> {
        let scopes: Vec<Option<String>> = match &from.module {
            Some(m) => vec![Some(m.clone()), None],
            None => vec![None],
        };
        for scope in scopes {
            let depth = if scope == from.module {
                from.ns.len()
            } else {
                0
            };
            for k in (0..=depth).rev() {
                let mut full = from.ns[..k].to_vec();
                full.extend(segs.iter().cloned());
                let key = (scope.clone(), full);
                if self.declared.contains(&key) || self.aliased.contains(&key) {
                    return Some(key);
                }
            }
        }
        None
    }
}

/// What an alias's own type lacks for an enum it would add.
fn lacking_enum(named: Option<&Named>) -> String {
    match named {
        Some(n) if n.id.is_some() => format!("the enum `{}`", n.name),
        _ => "an enum".into(),
    }
}

/// The warning for an alias the IR doesn't declare.
fn not_lowered(alias: &str, why: &str) -> String {
    format!("`type {alias}`: {why}, so the alias is not lowered")
}

pub(crate) fn abi_scalar(s: crate::ir::AbiScalar) -> abi::Scalar {
    abi::Scalar::from_name(s.as_str()).expect("every tag scalar is an IR scalar")
}

/// `t` without the empties written on it, and whether it had a `?` and a
/// `!`.
pub(crate) fn split_empties(mut t: abi::Type) -> (abi::Type, bool, bool) {
    let (mut undefined, mut null) = (false, false);
    while let abi::Type::Nullable(inner, n) = t {
        undefined |= !n;
        null |= n;
        t = *inner;
    }
    (t, undefined, null)
}

/// `t` under a TS union's `null` and `undefined`, beside the empties it
/// has: the two together are `T?`, or `T?!` under `--strict-nullable`
/// (IR.md §9).
pub(crate) fn with_empties(t: abi::Type, null: bool, undefined: bool, strict: bool) -> abi::Type {
    use abi::Type as T;
    let (t, had_undefined, had_null) = split_empties(t);
    match (undefined || had_undefined, null || had_null) {
        (false, false) => t,
        (true, true) if strict && t != T::Any => T::optional(T::optional(t, false), true),
        (true, _) => T::optional(t, false),
        (false, true) => T::optional(t, true),
    }
}

/// A type argument: the box of an unboxed type (IR.md §13).
pub(crate) fn boxed(t: abi::Type) -> abi::Type {
    use abi::Type as T;
    match t {
        T::Scalar(s) => T::ScalarBox(s),
        T::Str => T::StrBox,
        T::BigInt => T::BigIntBox,
        T::Vec(e) => T::VecBox(e),
        T::Array(e) => T::ArrBox(e),
        T::Tuple(ts) => T::TupleBox(ts),
        T::Nullable(t, n) => T::Nullable(Box::new(boxed(*t)), n),
        t => t,
    }
}

/// Swap `from` for `to` where `t` is that enum, or an optional of it.
fn repath(t: &mut abi::Type, from: &abi::Type, to: &abi::Type) {
    match t {
        abi::Type::Nullable(e, _) => repath(e, from, to),
        t if t == from => *t = to.clone(),
        _ => {}
    }
}

/// The values of numeric literals, when every one is an integer.
pub(crate) fn int_literals(nums: &[f64]) -> Option<Vec<i64>> {
    nums.iter()
        .map(|&n| (n.fract() == 0.0 && n.abs() < 9.007_199_254_740_992e15).then_some(n as i64))
        .collect()
}

/// The narrowest of `i32`, `u32` and `i64` holding every value.
pub(crate) fn int_carrier(values: &[i64]) -> abi::Scalar {
    let fits = |lo: i64, hi: i64| values.iter().all(|v| (lo..=hi).contains(v));
    if fits(i32::MIN.into(), i32::MAX.into()) {
        abi::Scalar::I32
    } else if fits(0, u32::MAX.into()) {
        abi::Scalar::U32
    } else {
        abi::Scalar::I64
    }
}

/// The element of a typed array class (IR.md §11). `Uint8ClampedArray`
/// has none: a `u8[]` crosses as a `Uint8Array`.
fn typed_array_scalar(name: &str) -> Option<abi::Scalar> {
    use abi::Scalar as S;
    Some(match name {
        "Int8Array" => S::I8,
        "Uint8Array" => S::U8,
        "Int16Array" => S::I16,
        "Uint16Array" => S::U16,
        "Int32Array" => S::I32,
        "Uint32Array" => S::U32,
        "BigInt64Array" => S::I64,
        "BigUint64Array" => S::U64,
        "Float16Array" => S::F16,
        "Float32Array" => S::F32,
        "Float64Array" => S::F64,
        _ => return None,
    })
}

/// A unit arm for the literal `s`, named for it.
fn push_literal(arms: &mut Vec<abi::Arm>, s: &str) {
    let name = names::unique(&names::pascal(s), |n| arms.iter().any(|a| a.name == n));
    arms.push(abi::Arm {
        meta: abi::Meta {
            attrs: abi::Attrs {
                js: vec![abi::JsEntry::Literal(s.to_string())],
                ..Default::default()
            },
            ..Default::default()
        },
        name,
        payload: Vec::new(),
        value: None,
    });
}

/// A written value's types, each typed array paired with its copy,
/// `T[]`: the class keeps identity, the copy reads the language's own
/// memory. A `number[]` (`bigint[]`) beside it is the same copy.
pub(crate) fn pair_typed_arrays(values: Vec<abi::Type>) -> Vec<abi::Type> {
    use abi::Type as T;
    let mut out: Vec<T> = Vec::new();
    let mut copies = Vec::new();
    for v in values {
        let elem = match &v {
            T::Named(r) if r.args.is_empty() => {
                r.path.segments.last().and_then(|n| typed_array_scalar(n))
            }
            _ => None,
        };
        out.push(v);
        if let Some(s) = elem {
            let copy = T::Vec(Box::new(T::Scalar(s)));
            if !out.contains(&copy) {
                out.push(copy);
                copies.push(s);
            }
        }
    }
    if let [s] = copies.as_slice() {
        let array = if matches!(s, abi::Scalar::I64 | abi::Scalar::U64) {
            abi::Scalar::I64
        } else {
            abi::Scalar::F64
        };
        out.retain(|v| *v != T::Array(Box::new(T::Scalar(array))));
    }
    out
}

/// Whether a union alias of the written `values` is written as the union
/// written out: they hold a typed array that pairs, beside an array, which
/// already keeps the alias from being passed whole. A `Float16Array`
/// keeps the alias its enum: Rust has no `f16` slice to bind its copy by.
pub(crate) fn pairs_beside_array(values: &[abi::Type]) -> bool {
    let paired = pair_typed_arrays(values.to_vec());
    let half = abi::Type::Vec(Box::new(abi::Type::Scalar(abi::Scalar::F16)));
    values.iter().any(|v| matches!(v, abi::Type::Array(_)))
        && paired != values
        && !paired.contains(&half)
}

/// Whether the TS spelling `ts` names the identifier `name`.
fn mentions(ts: &str, name: &str) -> bool {
    ts.match_indices(name).any(|(i, _)| {
        let word = |c: char| c.is_alphanumeric() || c == '_' || c == '$';
        !ts[..i].ends_with(word) && !ts[i + name.len()..].starts_with(word)
    })
}
