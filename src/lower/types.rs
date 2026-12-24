//! Type lowering: TypeScript types to IR types.
//!
//! Unions are read off as [`Leaf`]s, through aliases, so a parameter can
//! expand them into overloads ([`super::callables`]) and any other position
//! can join them into one type: `T?`, `T?!`, or a union (IR.md §8).

use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use ts_gen_abi::ir as abi;
use ts_gen_abi::resolve::Location;
use ts_gen_abi::text::print_type;

use super::{names, LitParam, Lowerer, Place, Rename, Stating};
use crate::context::TypeId;
use crate::ir::{
    EnumSource, FunctionSig, StringEnumDecl, TypeAliasDecl, TypeKind, TypeParam, TypeRef, Width,
};
use crate::parse::scope::{Binding, ScopeId};

/// Where a type is read, and what it reads against.
#[derive(Clone)]
pub(crate) struct Tcx {
    pub scope: ScopeId,
    /// Where the use is: paths print relative to it.
    pub place: Place,
    /// The name of the use, a property, callable or parameter, as the part
    /// it is of a name made up for the use.
    pub anchor: String,
    /// That name as the source writes it, which a diagnostic says: a
    /// parameter's or a type parameter's after the name of what it is one
    /// of (`walk.node`), since alone it is nothing the source declares.
    pub written: String,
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
    /// A type argument, which holds no `buffer`: its two classes stay a
    /// union there.
    pub arg: bool,
    /// A `{@slice view}` parameter, whose `buffer` is written by arm
    /// beside its view.
    pub view: bool,
    /// A member of an interface as a class that implements it has it
    /// (IR.md §4), whose own type parameters are apart from the names its
    /// interface's arguments are written with.
    pub copied: bool,
    /// Where the IR has the class or interface the use is a type of.
    pub holder: Option<Location>,
}

/// What a use is of the declaration holding it.
#[derive(Clone)]
pub(crate) enum Site {
    /// A property, a variable, or a callable as a whole.
    Value,
    /// A setter's value.
    Set,
    /// A parameter of a callable.
    Param,
    /// A callable's result.
    Result,
}

impl Tcx {
    /// Where the use is, for diagnostics: `Owner.member`, and a parameter
    /// or type parameter after what it is one of (`Owner.member.param`),
    /// each as the source writes it.
    pub fn location(&self) -> String {
        match &self.owner {
            Some(o) if *o != self.written => format!("`{o}.{}`", self.written),
            _ => format!("`{}`", self.written),
        }
    }

    pub fn new(scope: ScopeId, place: &Place, anchor: &str) -> Tcx {
        Tcx {
            scope,
            place: place.clone(),
            anchor: names::pascal(anchor),
            written: anchor.to_string(),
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
            copied: false,
            holder: None,
        }
    }

    /// A type argument of the use.
    pub fn arg(&self) -> Tcx {
        Tcx {
            arg: true,
            ..self.clone()
        }
    }

    /// A position inside the use's type, an element, a result or a
    /// parameter, which a type argument's is not.
    pub fn within(&self) -> Tcx {
        Tcx {
            arg: false,
            ..self.clone()
        }
    }

    /// A use in the class or interface `owner`, named `decl` in the IR.
    pub fn owned(scope: ScopeId, place: &Place, owner: &str, decl: &str) -> Tcx {
        Tcx {
            owner: Some(owner.to_string()),
            decl: Some(decl.to_string()),
            holder: Some(place.location(decl)),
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
            written: anchor.to_string(),
            ..self.clone()
        }
    }

    /// Whether the use is an import's parameter or setter value, which a
    /// union alias whose typed arrays [pair](pairs_beside_array) is written
    /// out for.
    pub fn written_out(&self) -> bool {
        !self.export && matches!(self.site, Site::Param | Site::Set)
    }

    /// The value of the setter this is.
    pub fn set(&self) -> Tcx {
        Tcx {
            site: Site::Set,
            ..self.clone()
        }
    }

    /// The parameter `name` of the callable this is, which the source
    /// writes as `written`.
    pub fn param(&self, name: &str, written: &str) -> Tcx {
        Tcx {
            anchor: names::pascal(name),
            written: self.of(written),
            site: Site::Param,
            ..self.clone()
        }
    }

    /// The type parameter `name` of the declaration or callable this is.
    pub fn tparam(&self, name: &str) -> Tcx {
        Tcx {
            anchor: names::pascal(name),
            written: self.of(name),
            ..self.clone()
        }
    }

    /// `name` after the name of the use, which it is one of.
    fn of(&self, name: &str) -> String {
        match self.written.is_empty() {
            true => name.to_string(),
            false => format!("{}.{name}", self.written),
        }
    }

    /// The result of the callable this is.
    pub fn returned(&self) -> Tcx {
        Tcx {
            site: Site::Result,
            ..self.clone()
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

impl Leaf {
    /// A lowered member. One holding no value, as a type parameter bound
    /// to `undefined` is, is the union's `undefined`.
    fn of(t: abi::Type) -> Leaf {
        match t {
            abi::Type::Unit => Leaf::Undefined,
            t => Leaf::Ty(t),
        }
    }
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
    /// String literals beside `string`: an open set, whose union ends in
    /// the `Str` that takes any other string. `str` isn't in `values`
    /// then.
    pub open: bool,
    /// Number literals beside `number`, which stay arms.
    pub kept_nums: bool,
    /// Those of [`Leaves::kept_nums`] that are an open set, whose union
    /// ends in the `F64` that takes any other number: `string` isn't
    /// beside string literals too, so this one fallback is the union's.
    /// `f64` isn't in `values` then.
    pub open_nums: bool,
    /// The value types and literals in source order, which a union's arms
    /// follow.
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
        // Literals beside their primitive are an open set, which ends in
        // the primitive. Only one arm can take what's left, so beside both
        // `string` and `number` with literals of their own, each is a
        // tested arm.
        let f64 = abi::Type::Scalar(abi::Scalar::F64);
        let strs = !l.strs.is_empty() && l.values.contains(&abi::Type::Str);
        l.kept_nums = !l.nums.is_empty() && l.values.contains(&f64);
        if strs && !l.kept_nums {
            l.values.retain(|v| *v != abi::Type::Str);
            l.open = true;
        }
        if l.kept_nums && !strs {
            l.values.retain(|v| *v != f64);
            l.open_nums = true;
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

    /// The union's arms, as written: each literal it keeps and
    /// each value type where it's first written, a literal that widens as
    /// its primitive. A literal beside its primitive isn't an arm.
    fn arms(&self) -> Vec<Leaf> {
        let mut out: Vec<Leaf> = Vec::new();
        for leaf in &self.order {
            let arm = match leaf {
                Leaf::Num(_) if self.kept_nums => leaf.clone(),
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
                Leaf::Num(n) => self.nums.contains(n),
                _ => false,
            };
            if kept && !out.contains(&arm) {
                out.push(arm);
            }
        }
        let nums = if self.kept_nums { self.nums.len() } else { 0 };
        debug_assert_eq!(out.len(), self.values.len() + self.strs.len() + nums);
        out
    }

    /// The union's values, without its empties.
    pub(crate) fn value(&self) -> Leaves {
        Leaves {
            null: false,
            undefined: false,
            ..self.clone()
        }
    }

    /// The union of the one literal the leaves are beside their empties,
    /// which reads and is written as the enum of it (IR.md §8): another
    /// literal only adds an arm.
    pub(crate) fn lone(&self) -> Option<abi::Type> {
        if self.top || self.open || self.open_nums || !self.values.is_empty() {
            return None;
        }
        let lit = match (&self.strs[..], &self.nums[..], &self.bools[..]) {
            ([s], [], []) => abi::Literal::Str(s.clone()),
            ([], [n], []) => num_literal(*n),
            ([], [], [b]) => abi::Literal::Bool(*b),
            _ => return None,
        };
        Some(abi::Type::Union(vec![abi::Type::Lit(lit)]))
    }

    /// Whether the union is a `buffer` and nothing else.
    fn buffer_only(&self) -> bool {
        self.values == [abi::Type::Buffer]
            && self.strs.is_empty()
            && self.nums.is_empty()
            && self.bools.is_empty()
            && !self.open
            && !self.open_nums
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
            TypeRef::StringLiteral(_) | TypeRef::NumberLiteral(..) | TypeRef::BooleanLiteral(_)
                if !cx.arg && self.leaves_of(t, cx).lone().is_some() =>
            {
                self.leaves_of(t, cx).lone().unwrap()
            }
            TypeRef::BooleanLiteral(_) => self.widened(t, T::Scalar(abi::Scalar::Bool), cx),
            TypeRef::NumberLiteral(n, width) => {
                self.typed_width(*n, width, cx);
                self.widened(t, T::Scalar(abi::Scalar::F64), cx)
            }
            TypeRef::StringLiteral(_) | TypeRef::Template { .. } => self.widened(t, T::Str, cx),
            TypeRef::AbiScalar(s) => T::Scalar(s.scalar()),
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
            TypeRef::Array(e) => T::Array(Box::new(self.inner(e, &cx.within()))),
            TypeRef::Tuple(items) if items.is_empty() => {
                self.warn(format!(
                    "{}: an empty tuple type reads as `Any`",
                    cx.location()
                ));
                T::Any
            }
            TypeRef::Tuple(items) => {
                T::Tuple(items.iter().map(|i| self.inner(i, &cx.within())).collect())
            }
            TypeRef::Union(_) | TypeRef::PropertyKey => self.join_type(t, cx, Read::Inner).0,
            TypeRef::Intersection(items) => self.intersection(items, cx),
            TypeRef::Function(sig) => T::Fn(Box::new(self.fn_type(sig, &cx.within()))),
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
                // A struct has no property for a lookup to read (IR.md
                // §4), itself or through an alias.
                if self.is_struct(&m, &cx.place) || self.names_struct(o, cx) {
                    self.warn(format!(
                        "{}: `{}` indexes the struct `{}`, which is no map, so it reads as `Any`",
                        cx.location(),
                        t.format_ts(),
                        o.format_ts()
                    ));
                    return T::Any;
                }
                // A lookup into one that reads as `Any` is `Any` too.
                if m == T::Any {
                    return T::Any;
                }
                let k = match &**i {
                    TypeRef::StringLiteral(s) => T::Lit(abi::Literal::Str(s.clone())),
                    i => self.ty(i, cx),
                };
                // A parameter the parse erased is no key where it is read:
                // an alias's `K extends keyof M`, unfolded at a use.
                match k {
                    T::Lit(_) | T::Named(_) => T::Index(Box::new(m), Box::new(k), None),
                    _ => {
                        self.warn(format!(
                            "{}: `{}` has no IR type and reads as `Any`",
                            cx.location(),
                            t.format_ts()
                        ));
                        T::Any
                    }
                }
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

    /// A numeric literal that is lowered as a type is no constant, which
    /// is all that takes the scalar a `@tw-abi` tag states for it.
    fn typed_width(&mut self, n: f64, width: &Width, cx: &Tcx) {
        for tag in &width.0 {
            self.stray_tag(*tag, n, &cx.location());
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

    /// The leaves of `t`, sorted.
    pub(crate) fn leaves_of(&mut self, t: &TypeRef, cx: &Tcx) -> Leaves {
        let mut raw = Vec::new();
        self.leaves(t, cx, &mut raw);
        Leaves::of(raw.into_iter().map(|(l, _)| l).collect())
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
            TypeRef::NumberLiteral(n, width) => {
                self.typed_width(*n, width, cx);
                out.push((Leaf::Num(*n), cx.clone()))
            }
            TypeRef::BooleanLiteral(b) => out.push((Leaf::Bool(*b), cx.clone())),
            TypeRef::Reference {
                segments,
                generic_args,
            } if self.utility(segments).is_some() => {
                self.utility_leaves(segments, generic_args, cx, written, out)
            }
            TypeRef::Reference { segments, .. } if self.evaluated_set(segments, cx).is_some() => {
                let set = self.evaluated_set(segments, cx).unwrap_or_default();
                out.extend(set.into_iter().map(|s| (Leaf::Str(s), cx.clone())));
            }
            TypeRef::Reference { segments, .. }
                if self
                    .resolve_id(segments, cx)
                    .is_some_and(|id| self.keeps_alias(id)) =>
            {
                let t = self.ty(t, cx);
                out.push((Leaf::of(t), cx.clone()));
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
                        None => out.push((Leaf::of(t), cx.clone())),
                    }
                }
            },
            _ => {
                let t = self.ty(t, cx);
                out.push((Leaf::of(t), cx.clone()));
            }
        }
    }

    /// The literals of a set of string literals an evaluated type left,
    /// which no declaration names: a reference to it is its union.
    fn evaluated_set(&self, segments: &[String], cx: &Tcx) -> Option<Vec<String>> {
        let id = self.resolve_id(segments, cx)?;
        match &self.gctx.get_type(id).kind {
            TypeKind::StringEnum(e) if undeclared(e) => Some(literals(e)),
            _ => None,
        }
    }

    /// The arm a union alias `m` is of a larger union, which nests whole
    /// (IR.md §8), and the alias's `null` and `undefined`, which join the
    /// parent's. An alias of literals alone gives the parent its literals
    /// instead, and a `written` one whose typed arrays pair doesn't nest.
    fn nested_alias(&mut self, m: &TypeRef, cx: &Tcx, written: bool) -> Option<Vec<Leaf>> {
        let TypeRef::Reference {
            segments,
            generic_args,
        } = m
        else {
            return None;
        };
        self.union_alias(segments, generic_args, cx)?;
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
                return None;
            }
        }
        let (t, ..) = split_empties(self.join_type(m, cx, Read::Inner).0);
        let empties = raw
            .into_iter()
            .map(|(l, _)| l)
            .filter(|l| matches!(l, Leaf::Null | Leaf::Undefined));
        Some(std::iter::once(Leaf::Ty(t)).chain(empties).collect())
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

    /// `Exclude`, `Extract` and `NonNullable` over leaves, with sets of
    /// string literals read as their literals.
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

    /// `t` as one type. A union alias read whole is the alias.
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
        let mut cx = cx.clone();
        if let TypeRef::Union(u) = t {
            let values = || {
                u.members()
                    .iter()
                    .filter(|m| !matches!(m, TypeRef::Null | TypeRef::Undefined))
            };
            cx.mixed |=
                values().any(|m| *m == TypeRef::BigInt) && values().any(|m| *m != TypeRef::BigInt);
        }
        if let Some((alias, null, undefined)) = self.alias_named(t, &cx) {
            if let Some((value, mut l)) = self.alias_ref(&alias, &cx) {
                l.null |= null;
                l.undefined |= undefined;
                return self.absent(value, &l, read);
            }
        }
        let leaves = self.leaves_of(t, &cx);
        self.join(leaves, &cx, read)
    }

    /// The union alias `t` reads as: a reference to one, also beside
    /// `null`, `undefined` and members the alias already holds
    /// (`WorkflowTimeoutDuration | number`). With the reference, and the
    /// `null` and `undefined` beside it.
    pub(crate) fn alias_named(&mut self, t: &TypeRef, cx: &Tcx) -> Option<(TypeRef, bool, bool)> {
        let members = match t {
            TypeRef::Union(u) => u.members(),
            t => std::slice::from_ref(t),
        };
        let rest: Vec<&TypeRef> = members
            .iter()
            .filter(|m| !matches!(m, TypeRef::Null | TypeRef::Undefined))
            .collect();
        let alias = *rest
            .iter()
            .find(|m| matches!(m, TypeRef::Reference { .. }))?;
        let TypeRef::Reference {
            segments,
            generic_args,
        } = alias
        else {
            return None;
        };
        self.union_alias(segments, generic_args, cx)?;
        let (mut null, mut undefined) = super::assoc::absent(t);
        if rest.len() > 1 {
            let same = |a: &Leaves, b: &Leaves| {
                a.values == b.values
                    && a.strs == b.strs
                    && a.nums == b.nums
                    && a.bools == b.bools
                    && a.open == b.open
                    && a.open_nums == b.open_nums
            };
            let mut raw = Vec::new();
            for t in &rest {
                self.leaves(t, cx, &mut raw);
            }
            let whole = Leaves::of(raw.into_iter().map(|(l, _)| l).collect());
            let own = self.leaves_of(alias, cx);
            if !same(&whole, &own) {
                return None;
            }
            null |= whole.null;
            undefined |= whole.undefined;
        }
        Some((alias.clone(), null, undefined))
    }

    /// The reference a use of the union alias `m` writes, with the alias's
    /// leaves, when the IR declares the alias and it reads at the use as
    /// its declaration does with the arguments in place. A use that reads
    /// it otherwise writes the union out: a type argument's `ArrayBuffer |
    /// ArrayBufferView`, an argument that joins another arm.
    pub(crate) fn alias_ref(&mut self, m: &TypeRef, cx: &Tcx) -> Option<(abi::Type, Leaves)> {
        let TypeRef::Reference {
            segments,
            generic_args,
        } = m
        else {
            return None;
        };
        let (id, args, argcx) = self.union_alias(segments, generic_args, cx)?;
        let own = self.union_type(id)?;
        let place = self.alias_place(id);
        let there = Tcx {
            place: place.clone(),
            ..cx.clone()
        };
        let l = self.leaves_of(m, &there);
        let (value, _) = self.join(l.value(), &there, Read::Inner);
        let alias = self.alias_decl(id).clone();
        let bound = Tcx {
            place: place.clone(),
            ..argcx.clone()
        };
        let given = self.bind(&alias.type_params, &args, alias.body_scope, &bound, None);
        let stated = |given: &HashMap<String, abi::Type>| {
            own.map(&|t| match t {
                abi::Type::Named(r) if r.args.is_empty() && r.path.base == abi::Base::Lexical => {
                    match r.path.segments.as_slice() {
                        [p] if alias.type_params.iter().any(|tp| tp.name == *p) => {
                            given.get(p).cloned()
                        }
                        _ => None,
                    }
                }
                _ => None,
            })
        };
        // A parameter the alias names as a type argument reads the box of
        // what it's given, which the reference then states.
        let boxes: HashMap<String, abi::Type> =
            (given.iter().map(|(p, t)| (p.clone(), boxed(t.clone())))).collect();
        let args = match (value == stated(&given), value == stated(&boxes)) {
            (true, _) => args
                .iter()
                .map(|a| self.type_arg(a, false, &argcx))
                .collect(),
            (_, true) => (alias.type_params.iter())
                .filter_map(|p| boxes.get(&p.name).cloned())
                .collect(),
            _ => return None,
        };
        let name = self.kept.get(&id)?.clone();
        let path = self.path_to(&place, &name, &cx.place);
        Some((abi::Type::Named(abi::TypeRef { path, args }), l))
    }

    /// The alias `value` is, where the use `t` is a reference to a union
    /// alias that states it: a part of what the use writes, its literals.
    pub(crate) fn alias_of_value(
        &mut self,
        t: Option<&TypeRef>,
        value: abi::Type,
        cx: &Tcx,
    ) -> abi::Type {
        let Some(
            t @ TypeRef::Reference {
                segments,
                generic_args,
            },
        ) = t
        else {
            return value;
        };
        let Some((id, ..)) = self.union_alias(segments, generic_args, cx) else {
            return value;
        };
        if self.union_type(id).as_ref() != Some(&value) {
            return value;
        }
        match self.alias_ref(t, cx) {
            Some((alias, _)) => alias,
            None => value,
        }
    }

    /// The union the alias `id` declares, at its place with its parameters
    /// open, declaring it at its first use. `None` for an alias the IR
    /// doesn't declare, and one whose members join into a type that is no
    /// union.
    fn union_type(&mut self, id: TypeId) -> Option<abi::Type> {
        if let Some(t) = self.unions.get(&id) {
            return t.clone();
        }
        // An alias that reaches itself reads through there.
        self.unions.insert(id, None);
        let t = self.declare_union(id);
        self.unions.insert(id, t.clone());
        t
    }

    fn declare_union(&mut self, id: TypeId) -> Option<abi::Type> {
        let key = self.alias_key(id);
        // A lib declares one a root names, as it does a function alias,
        // and the builtin `Intl.LocalesArgument` is declared where named.
        let written = self.written_alias(id) && self.alias_places.contains_key(&id);
        let stated = (written || self.gctx.builtin_type_ids.contains(&id))
            && !self.left_out.aliases.contains_key(&id);
        if !stated || self.alias_taken(&key) {
            return None;
        }
        let alias = self.alias_decl(id).clone();
        let place = self.alias_place(id);
        let name = names::escape_type(&alias.name);
        let cx = Tcx::new(alias.body_scope, &place, &alias.name);
        let args: Vec<TypeRef> = alias
            .type_params
            .iter()
            .map(|p| TypeRef::ident(&p.name))
            .collect();
        let state = |l: &mut Self| {
            let (target, acx) = l.alias_of(id, &args, &cx)?;
            let leaves = l.leaves_of(&target, &acx);
            let (ty, _) = l.join(leaves.value(), &acx, Read::Inner);
            let tparams = l.alias_tparams(&alias.type_params, &cx);
            matches!(ty, abi::Type::Union(_)).then_some((ty, tparams))
        };
        let (ty, tparams) = match self.stating.is_some() {
            // Another alias's own type is the first to name it, and adds
            // nothing else to the IR.
            true => {
                let (stated, own) = self.stating(state);
                match stated.filter(|_| own.lacks.is_none()) {
                    Some(stated) => {
                        self.settle(own);
                        stated
                    }
                    None => {
                        self.forget(own);
                        return None;
                    }
                }
            }
            false => state(self)?,
        };
        self.kept.insert(id, name.clone());
        self.declared.insert(key.clone());
        if let Some(set) = self.literal_set(&ty, &place) {
            self.literals.insert(key.clone(), set);
        }
        self.union_aliases.insert(key, ty.clone());
        if self.stating.is_none() {
            self.taken.claim(&name);
        }
        let decl = abi::Alias {
            meta: abi::Meta {
                doc: names::doc(&self.gctx.get_type(id).doc),
                ..abi::Meta::default()
            },
            name,
            tparams,
            ty: ty.clone(),
        };
        match &mut self.stating {
            Some(stating) => stating.named.push((id, decl)),
            None => self.container(&place).synth.push(abi::Decl::Alias(decl)),
        }
        Some(ty)
    }

    /// Join a union's leaves into one type.
    pub(crate) fn join(&mut self, mut l: Leaves, cx: &Tcx, read: Read) -> (abi::Type, bool) {
        use abi::Type as T;
        // `any` holds `null` and `undefined`, so they add nothing to it.
        if l.top {
            return (T::Any, false);
        }
        if cx.arg && l.buffer_only() {
            l.unfold_buffer();
        }
        if let Some(value) = self.literal_arms(&l, cx) {
            return self.absent(value, &l, read);
        }
        // A type argument's literal is a value of its primitive, but where
        // its parameter takes literals alone (IR.md §13).
        if let Some(value) = l.lone().filter(|_| !cx.arg) {
            return self.absent(value, &l, read);
        }
        if !l.nums.is_empty() && !l.kept_nums {
            let nums: Vec<String> = l.nums.iter().map(f64::to_string).collect();
            self.warn(format!(
                "{}: the literal type `{}` widens to `f64`",
                cx.location(),
                nums.join(" | ")
            ));
            l.values.push(T::Scalar(abi::Scalar::F64));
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
        let value = match (l.values.len(), l.strs.len() + l.nums.len()) {
            // Nothing but `undefined` holds no value, and nothing at all
            // is no result.
            (0, 0) if !l.null && (l.undefined || read == Read::Result) => return (T::Unit, false),
            (0, 0) => T::Any,
            (1, 0) => l.values.pop().unwrap(),
            (0, 1) if !l.open && !l.open_nums => {
                self.warn(format!(
                    "{}: the literal type `{:?}` widens to `str`",
                    cx.location(),
                    l.strs[0]
                ));
                T::Str
            }
            _ => self.union(&l, cx),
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

    /// The union of the leaves' literals and value types (IR.md §8), an
    /// arm for each in the order written, an open set's `Str` last. An
    /// arm's empties are the union's.
    ///
    /// Among string literals alone a member that is a set of them comes
    /// first, as the alias it is, then the literals no such arm holds.
    /// One that shares a literal with an earlier one is its other
    /// literals, a TypeScript `enum`, which would nest, is its literals,
    /// and a set that holds every literal is the union.
    pub(crate) fn union(&mut self, l: &Leaves, cx: &Tcx) -> abi::Type {
        use abi::Type as T;
        let lit = |s: &String| T::Lit(abi::Literal::Str(s.clone()));
        let arms = l.arms();
        let sets: Option<Vec<Option<Vec<String>>>> = arms
            .iter()
            .map(|a| match a {
                Leaf::Ty(t) => self.literal_set(t, &cx.place).map(Some),
                Leaf::Str(_) => Some(None),
                _ => None,
            })
            .collect();
        let Some(sets) = sets.filter(|_| !l.open) else {
            let (mut out, mut null, mut undefined) = (Vec::new(), false, false);
            // The literals of the aliases so far, which list them in place.
            let mut held = Vec::new();
            for a in arms {
                match a {
                    Leaf::Str(s) if held.contains(&s) => {}
                    Leaf::Str(s) => out.push(lit(&s)),
                    Leaf::Num(n) => out.push(T::Lit(num_literal(n))),
                    Leaf::Ty(t) => {
                        let key = self.type_key(&t, &cx.place);
                        if !key.is_some_and(|k| self.enums.contains(&k)) {
                            held.extend(self.literal_set(&t, &cx.place).unwrap_or_default());
                        }
                        let (t, u, n) = split_empties(t);
                        undefined |= u;
                        null |= n;
                        out.push(t);
                    }
                    _ => {}
                }
            }
            if l.open {
                out.push(T::StrBox);
            }
            if l.open_nums {
                out.push(T::ScalarBox(abi::Scalar::F64));
            }
            return with_empties(T::Union(out), null, undefined, self.opts.strict_nullable);
        };
        let mut all: Vec<&String> = sets.iter().flatten().flatten().collect();
        all.extend(&l.strs);
        all.sort();
        all.dedup();
        let whole = |set: &Vec<String>| {
            let mut set: Vec<&String> = set.iter().collect();
            set.sort();
            set.dedup();
            set == all
        };
        if let Some(at) = sets.iter().position(|s| s.as_ref().is_some_and(whole)) {
            if let Leaf::Ty(t) = &arms[at] {
                return t.clone();
            }
        }
        let mut out = Vec::new();
        let mut held: Vec<String> = Vec::new();
        let mut rest: Vec<String> = Vec::new();
        for (a, set) in arms.iter().zip(&sets) {
            let (Leaf::Ty(t), Some(set)) = (a, set) else {
                continue;
            };
            if set.iter().any(|s| held.contains(s)) {
                rest.extend(set.iter().cloned());
                continue;
            }
            held.extend(set.iter().cloned());
            match self.type_key(t, &cx.place) {
                Some(k) if self.enums.contains(&k) => out.extend(set.iter().map(lit)),
                _ => out.push(t.clone()),
            }
        }
        rest.extend(l.strs.iter().cloned());
        for s in rest {
            if !held.contains(&s) {
                out.push(lit(&s));
                held.push(s);
            }
        }
        T::Union(out)
    }

    /// The union of literals alone (IR.md §8), but for string literals
    /// alone: of more than one kind, or numbers alone. Each is an arm, in
    /// the order written, a set of string literals its literals. `None`
    /// for any other leaves: string literals alone, one literal, and one
    /// beside a type.
    pub(crate) fn literal_arms(&self, l: &Leaves, cx: &Tcx) -> Option<abi::Type> {
        use abi::Literal as L;
        let kinds = usize::from(!l.strs.is_empty() || !l.values.is_empty())
            + usize::from(!l.nums.is_empty())
            + usize::from(!l.bools.is_empty());
        let nums = kinds == 1 && l.nums.len() > 1;
        if l.top || l.open || l.kept_nums || kinds < 2 && !nums {
            return None;
        }
        let mut out: Vec<L> = Vec::new();
        for leaf in &l.order {
            let set = match leaf {
                Leaf::Str(s) => vec![L::Str(s.clone())],
                Leaf::Num(n) => vec![num_literal(*n)],
                Leaf::Bool(b) => vec![L::Bool(*b)],
                Leaf::Ty(t) => {
                    let set = self.literal_set(t, &cx.place)?;
                    set.into_iter().map(L::Str).collect()
                }
                _ => continue,
            };
            for lit in set {
                if !out.contains(&lit) {
                    out.push(lit);
                }
            }
        }
        Some(abi::Type::Union(
            out.into_iter().map(abi::Type::Lit).collect(),
        ))
    }

    /// The string literals `t` is a union of, read at `from`: written in
    /// place, or the alias's or the `enum`'s it names.
    pub(crate) fn literal_set(&self, t: &abi::Type, from: &Place) -> Option<Vec<String>> {
        let abi::Type::Union(arms) = t else {
            return self.literals.get(&self.type_key(t, from)?).cloned();
        };
        let mut out = Vec::new();
        for a in arms {
            let set = match a {
                abi::Type::Lit(abi::Literal::Str(s)) => vec![s.clone()],
                a => self.literal_set(a, from)?,
            };
            for s in set {
                if !out.contains(&s) {
                    out.push(s);
                }
            }
        }
        Some(out)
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
        t.map(&|t| {
            let (module, full) = self.type_key(t, from)?;
            let (name, ns) = full.split_last()?;
            let place = Place {
                module,
                ns: ns.to_vec(),
            };
            Some(abi::Type::Named(abi::TypeRef {
                path: self.path_to(&place, name, to),
                args: Vec::new(),
            }))
        })
    }

    /// The enum of one string literal, named for it, where a union would
    /// have one arm: a literal-only type parameter's argument, and its
    /// row.
    pub(crate) fn lone_literal(&mut self, s: &str, cx: &Tcx) -> abi::Type {
        let key = format!("lit:{:?}:{s:?}", cx.place);
        let name = names::lone(s);
        let arm = abi::Arm {
            meta: abi::Meta {
                attrs: abi::Attrs {
                    js: vec![abi::JsEntry::Literal(abi::Literal::Str(s.to_string()))],
                    ..Default::default()
                },
                ..Default::default()
            },
            name: name.clone(),
            payload: Vec::new(),
            value: None,
        };
        let t = self.declare_enum(key.clone(), &name, vec![arm], Vec::new(), cx);
        if let Some((place, name)) = self.synth.get(&key).cloned() {
            let at = (place.module.clone(), place.child(&name).ns);
            self.enums.insert(at.clone());
            self.literals.insert(at, vec![s.to_string()]);
        }
        t
    }

    /// Declares the enum `key` is at the use's place, once, under a name
    /// no declaration there has: an error enum (IR.md §15).
    pub(crate) fn declare_enum(
        &mut self,
        key: String,
        base: &str,
        arms: Vec<abi::Arm>,
        extends: Vec<abi::Path>,
        cx: &Tcx,
    ) -> abi::Type {
        if let Some(t) = self.synth_ref(&key, &cx.place) {
            return t;
        }
        if self.lacks(|| "an enum".into()) {
            return abi::Type::Any;
        }
        let place = cx.place.clone();
        let base = names::escape_type(base);
        // No declaration of the place has its words.
        let beside = |n: &str| {
            let words = ts_gen_abi::naming::key(n);
            self.declared.iter().any(|(module, path)| {
                let here = *module == place.module && path.len() == place.ns.len() + 1;
                let named = |last: &String| ts_gen_abi::naming::key(last) == words;
                here && path.starts_with(&place.ns) && path.last().is_some_and(named)
            })
        };
        let name = names::unique(&base, beside);
        let (module, path) = (place.module.clone(), place.child(&name).ns);
        self.taken.claim(&name);
        self.declared.insert((module.clone(), path.clone()));
        self.made_up.insert((module, path));
        self.container(&place)
            .synth
            .push(abi::Decl::Enum(abi::Enum {
                meta: abi::Meta::default(),
                name: name.clone(),
                carrier: None,
                extends,
                arms,
                members: Vec::new(),
            }));
        self.synth.insert(key.clone(), (place, name));
        self.synth_ref(&key, &cx.place).unwrap()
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
        self.alias_of(id, args, cx)
    }

    fn alias_of(&mut self, id: TypeId, args: &[TypeRef], cx: &Tcx) -> Option<(TypeRef, Tcx)> {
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

    /// Whether a use names the alias `id` as a function alias: one of the
    /// input's that lowers the same wherever it's used.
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
        // A struct is no map, and bounds no parameter that is one.
        let declared = |segments: &[String]| {
            self.resolve_id(segments, cx).is_some_and(|id| {
                matches!(
                    self.gctx.get_type(id).kind,
                    TypeKind::Interface(_) | TypeKind::Class(_)
                ) && !self.is_struct_decl(id)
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
            | TypeRef::NumberLiteral(..)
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
            self.taken.claim(&name);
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
        if let Some(warning) = self.left_out.aliases.get(&id) {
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

    /// Drop the aliases an alias with no declaration was the first to
    /// name. Each is stated again in its own turn.
    fn forget(&mut self, own: Stating) {
        for (id, _) in own.named {
            let key = self.alias_key(id);
            self.kept.remove(&id);
            self.unions.remove(&id);
            self.declared.remove(&key);
            self.fn_aliases.remove(&key);
            self.union_aliases.remove(&key);
            self.literals.remove(&key);
        }
    }

    /// Declare the alias `id` (IR.md §3), unless a use did: its own type,
    /// lowered where the alias is with its parameters open. The
    /// declaration is all it adds to the IR, so an alias whose type takes
    /// more is left out instead, with the warning returned.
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
        if let Some(warning) = self.left_out.aliases.get(&id) {
            return Some(warning.clone());
        }
        let alias = alias.clone();
        let place = self.alias_place(id);
        let name = names::escape_type(&alias.name);
        let key = self.alias_key(id);
        let cx = Tcx::new(alias.body_scope, &place, &alias.name);
        // Read as a use reads it, so a union alias is declared as one.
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
        let ((ty, tparams), own) = self.stating(|l| {
            let tparams = l.alias_tparams(&alias.type_params, &cx);
            // A use reads a lib utility's name as the utility.
            let ty = match l.utility(&segments).and(l.alias_of(id, &args, &cx)) {
                Some((target, acx)) => l.union_type(id).unwrap_or_else(|| l.ty(&target, &acx)),
                None => l.reference(&segments, &args, &cx),
            };
            (ty, tparams)
        });
        if self.kept.contains_key(&id) {
            self.settle(own);
            return None;
        }
        let target = alias.target.format_ts();
        let why = match (&own.lacks, &ty) {
            (Some(what), _) => Some(format!("`{target}` takes {what}, which no use declares")),
            (_, abi::Type::Unit) => Some(format!("`{target}` holds no value")),
            (_, abi::Type::Any) if !own.warnings.is_empty() => {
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

    /// Record each type the export map `exports`, a script's or a
    /// namespace's at `place`, has under another name than its block does.
    pub(crate) fn index_renames(&mut self, exports: ScopeId, place: &Place) {
        let gctx = self.gctx;
        for (public, local, scope) in gctx.exports.bindings(exports) {
            // `default` is an export's name, and no type's.
            let named = public != "default" && ts_gen_abi::text::is_ident(public);
            if public == local || !named {
                continue;
            }
            let Some(target) = self.renamed_type(local, scope) else {
                continue;
            };
            let rename = Rename {
                place: place.clone(),
                public: public.to_string(),
                local: local.to_string(),
                scope,
                target,
            };
            let key = rename.key();
            let root = (self.opts.lib.as_ref())
                .is_none_or(|lib| key.0.is_none() && lib.roots.contains(&key.1.join(".")));
            if !root || self.renames.iter().any(|r| r.key() == key) {
                continue;
            }
            if !self.left_out.renames.contains_key(&key) {
                self.aliased.insert(key);
            }
            self.renames.push(rename);
        }
    }

    /// The type declaration the name `local` reads as in `scope`. A value
    /// or a namespace is no type to alias.
    fn renamed_type(&self, local: &str, scope: ScopeId) -> Option<TypeId> {
        let Some(Binding::Declared(id)) = self.gctx.scopes.resolve_binding(scope, local) else {
            return None;
        };
        match &self.gctx.get_type(id).kind {
            TypeKind::StringEnum(e) if undeclared(e) => None,
            TypeKind::Class(_)
            | TypeKind::Interface(_)
            | TypeKind::DiscriminatedUnion(_)
            | TypeKind::StringEnum(_)
            | TypeKind::NumericEnum(_)
            | TypeKind::TypeAlias(_) => Some(id),
            _ => None,
        }
    }

    /// Declare the alias of a [`Rename`], as [`Self::declare_alias`] does
    /// one the input writes: the type its local name reads as where it's
    /// exported, with the type's own parameters open.
    pub(crate) fn declare_rename(&mut self, rename: &Rename) -> Option<String> {
        let key = rename.key();
        if let Some(warning) = self.left_out.renames.get(&key) {
            return Some(warning.clone());
        }
        let left_out = |why: &str| {
            let Rename { local, public, .. } = rename;
            format!("`export {{ {local} as {public} }}`: {why}, so the alias is not lowered")
        };
        // A use that named it declared it, by the stub the parse has for
        // a re-export of a declaration outside the block.
        let stated = |id: &TypeId| !self.written_alias(*id) && self.alias_key(*id) == key;
        if self.kept.keys().any(stated) {
            return None;
        }
        if self.alias_taken(&key) {
            return Some(left_out("another declaration has its name"));
        }
        let (params, body) = match &self.gctx.get_type(rename.target).kind {
            TypeKind::Class(c) => (c.type_params.clone(), c.body_scope),
            TypeKind::Interface(i) => (i.type_params.clone(), i.body_scope),
            TypeKind::DiscriminatedUnion(d) => (d.type_params.clone(), d.body_scope),
            TypeKind::TypeAlias(a) => (a.type_params.clone(), a.body_scope),
            _ => (Vec::new(), rename.scope),
        };
        // The parameters are in scope in the type alone.
        let scope = match params.is_empty() {
            true => rename.scope,
            false => body,
        };
        let cx = Tcx::new(scope, &rename.place, &rename.public);
        let segments = [rename.local.clone()];
        if self.resolve_id(&segments, &cx) != Some(rename.target) {
            return Some(left_out(&format!(
                "the generic `{}` has another name where it's declared",
                rename.local
            )));
        }
        let args: Vec<TypeRef> = params.iter().map(|p| TypeRef::ident(&p.name)).collect();
        let kept: Vec<TypeParam> = (params.into_iter())
            .filter(|p| !self.dropped(p, scope))
            .collect();
        let ((ty, tparams), own) = self.stating(|l| {
            let tparams = l.alias_tparams(&kept, &cx);
            (l.reference(&segments, &args, &cx), tparams)
        });
        let why = match (&own.lacks, &ty) {
            (Some(what), _) => format!("`{}` takes {what}, which no use declares", rename.local),
            (_, abi::Type::Unit) => format!("`{}` holds no value", rename.local),
            (_, abi::Type::Any) if !own.warnings.is_empty() => {
                format!("`{}` has no IR type", rename.local)
            }
            _ => {
                self.settle(own);
                self.declared.insert(key);
                let alias = abi::Alias {
                    meta: abi::Meta::default(),
                    name: names::escape_type(&rename.public),
                    tparams,
                    ty,
                };
                let synth = &mut self.container(&rename.place).synth;
                synth.push(abi::Decl::Alias(alias));
                return None;
            }
        };
        self.forget(own);
        Some(left_out(&why))
    }

    /// A type argument, or a parameter's constraint. With `one`, for a
    /// literal-only parameter, a string literal alone
    /// (`RoundingOptions<"hour">`) is the enum of it, rather than its
    /// primitive.
    pub(crate) fn type_arg(&mut self, a: &TypeRef, one: bool, cx: &Tcx) -> abi::Type {
        if let Some(t) = self.void_arg(a, cx) {
            return t;
        }
        if let Some(s) = one.then(|| self.lone_string(a, cx)).flatten() {
            return self.lone_literal(&s, cx);
        }
        // A type parameter bound to `unit` (`Pair<T, T>` with `T =
        // undefined`) passes it on, alone or through an alias or a union.
        self.ty(a, &cx.arg())
    }

    /// The string literal `a` is alone, written out or named by an alias
    /// of it, which declares nothing.
    fn lone_string(&mut self, a: &TypeRef, cx: &Tcx) -> Option<String> {
        let TypeRef::Reference {
            segments,
            generic_args,
        } = a
        else {
            return match a {
                TypeRef::StringLiteral(s) => Some(s.clone()),
                _ => None,
            };
        };
        match self.evaluated_set(segments, cx) {
            Some(set) => match set.as_slice() {
                [s] => Some(s.clone()),
                _ => None,
            },
            None if generic_args.is_empty() => {
                let (target, acx) = self.alias(segments, &[], cx)?;
                self.lone_string(&target, &acx)
            }
            None => None,
        }
    }

    /// `undefined`, `void` or `never` as a type argument: `unit`, the
    /// unboxed `Unit` (IR.md §3).
    fn void_arg(&mut self, a: &TypeRef, cx: &Tcx) -> Option<abi::Type> {
        match a {
            TypeRef::Undefined | TypeRef::Void => Some(abi::Type::Unit),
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

    /// The union alias a reference names, through the aliases of it
    /// (`type RetentionDuration = SleepDuration`), with the arguments it's
    /// given and the context they read in.
    pub(crate) fn union_alias(
        &self,
        segments: &[String],
        args: &[TypeRef],
        cx: &Tcx,
    ) -> Option<(TypeId, Vec<TypeRef>, Tcx)> {
        if self.utility(segments).is_some() {
            return None;
        }
        let mut id = self.resolve_id(segments, cx)?;
        let mut args = args.to_vec();
        let mut cx = cx.clone();
        let mut seen = HashSet::new();
        loop {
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
                TypeRef::Union(u) if u.values().len() > 1 => return Some((id, args, cx)),
                // A lone literal is the enum of it, so its alias is too.
                TypeRef::StringLiteral(_)
                | TypeRef::NumberLiteral(..)
                | TypeRef::BooleanLiteral(_) => return Some((id, args, cx)),
                _ => return None,
            }
        }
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
    pub(crate) fn bind(
        &mut self,
        params: &[TypeParam],
        args: &[TypeRef],
        scope: ScopeId,
        cx: &Tcx,
        decl: Option<(&Place, &str)>,
    ) -> HashMap<String, abi::Type> {
        let mut map = (*cx.subst).clone();
        for (i, p) in params.iter().enumerate() {
            let one = decl.is_some_and(|(place, name)| {
                let k = params[..i]
                    .iter()
                    .filter(|p| !self.dropped(p, scope))
                    .count();
                self.lit_args
                    .contains_key(&(place.clone(), name.to_string(), k))
            });
            let t = match (args.get(i), &p.default) {
                (Some(a), _) => self.type_arg(a, one, cx),
                // A default may name the parameters before it.
                (None, Some(d)) => {
                    let dcx = Tcx {
                        scope,
                        subst: Rc::new(map.clone()),
                        ..cx.clone()
                    };
                    let lone = one.then(|| self.lone_string(d, &dcx)).flatten();
                    match (lone, decl) {
                        // The declaration's default, under one key: the
                        // enum where the declaration is, not the use.
                        (Some(s), Some((place, _))) => {
                            let at = Tcx {
                                place: place.clone(),
                                ..dcx
                            };
                            let t = self.lone_literal(&s, &at);
                            self.rebase(&t, place, &cx.place)
                        }
                        _ => self.type_arg(d, one, &dcx),
                    }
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
        if self.utility(segments).is_some() || self.evaluated_set(segments, cx).is_some() {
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
                if self.union_alias(segments, args, cx).is_some() {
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
                let new = self.lit_args.contains_key(&to) && !self.in_bound(&to, &t);
                if new && !self.lacks(|| format!("`{}` of other literals", info.name)) {
                    self.lit_args.entry(to).or_default().push(t);
                }
            }
        }
        kept.iter().map(|p| boxed(bound[&p.name].clone())).collect()
    }

    /// Whether the bound of the literal-only parameter `to` lists `t`: a
    /// union is its literals in their order, in place or through an alias
    /// (IR.md §8), and an enum the declaration it is.
    pub(crate) fn in_bound(&self, to: &LitParam, t: &abi::Type) -> bool {
        let union = |t: &abi::Type| {
            let key = self.type_key(t, &to.0);
            let declared = key.is_some_and(|k| self.enums.contains(&k));
            self.literal_set(t, &to.0).filter(|_| !declared)
        };
        let args = self.lit_args.get(to).map_or(&[][..], Vec::as_slice);
        (args.iter()).any(|a| a == t || union(a).is_some_and(|set| Some(set) == union(t)))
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

    /// Whether `name` is a global of TypeScript's own lib that the
    /// producer reads with no declaration of it: a built-in of the model,
    /// a type [`Self::lib`] has a reading of, a utility type.
    pub(crate) fn reads_undeclared(name: &str) -> bool {
        crate::parse::builtins::is_builtin(name)
            || crate::parse::eval::is_utility(name)
            || INTERFACE_BUILTINS.contains(&name)
            || matches!(
                name,
                "PromiseLike" | "Record" | "ReadonlySet" | "ReadonlyMap" | "ReadonlyArray"
            )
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
                    Some(a) => self.nulled(a, &cx.within()),
                    None => abi::Type::Unit,
                };
                abi::Type::Future(Box::new(inner), abi::Path::err())
            }
            "Object" => abi::Type::Any,
            "Record" => self.record(args, cx),
            "ArrayBufferLike" => self.reference(&["ArrayBuffer".to_string()], &[], cx),
            // The collection, read through the methods that don't change it.
            "ReadonlySet" => self.reference(&["Set".to_string()], args, cx),
            "ReadonlyMap" => self.reference(&["Map".to_string()], args, cx),
            "Array" | "ReadonlyArray" => match args.first() {
                Some(a) => abi::Type::Array(Box::new(self.inner(a, &cx.within()))),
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
                let t = self.stub(name, args, kind, cx);
                // Nothing says it's a lib's type: not the model's builtins,
                // not a `with` lib, not this lib's own declarations.
                let nowhere = declared.is_none()
                    && kind == abi::ClassKind::Class
                    && !self.lib_types.contains_key(name);
                if nowhere && t != abi::Type::Any {
                    self.nowhere.insert(name.to_string());
                }
                t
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
        self.taken.claim(name);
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
        if let Some((lib, arity, of)) = self.lib_types.get(name).cloned() {
            if !self.with_used.contains(&lib) && self.lacks(|| format!("the lib `{lib}`")) {
                return abi::Type::Any;
            }
            // A lib's enum of a union alias over type parameters is the
            // alias at their defaults.
            if of.is_none() && arity == 0 && args.iter().any(|a| *a != abi::Type::Any) {
                let written = abi::Type::Named(abi::TypeRef {
                    path: abi::Path::new(name.split('.').map(String::from)),
                    args: args.clone(),
                });
                self.warn(format!(
                    "`{}`: the lib `{lib}` declares `{name}` as an enum, which takes no type arguments, so they are dropped",
                    ts_gen_abi::text::print_type(&written)
                ));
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
        self.taken.claim(name);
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
            _ if self.hidden(&segs) => abi::Path::rooted(segs),
            _ => abi::Path::new(segs),
        }
    }

    /// Whether a type parameter in scope where a copy is written is what
    /// the path `segs` names there.
    fn hidden(&self, segs: &[String]) -> bool {
        matches!(segs, [name] if self.hides.contains(name))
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

    /// Whether `t`, read at `from`, names an interface with no `instance`,
    /// which the bridge tests for as any non-null object.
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
            !self.classes.contains(&k)
                && !self.tested.contains(&k)
                && !self.enums.contains(&k)
                && !self.fn_aliases.contains(&k)
                && !self.union_aliases.contains_key(&k)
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

    /// Whether `t`, read at `from`, is a union, or names an alias of one
    /// or an enum.
    pub(crate) fn is_enum(&self, t: &abi::Type, from: &Place) -> bool {
        matches!(t, abi::Type::Union(_))
            || self
                .type_key(t, from)
                .is_some_and(|k| self.enums.contains(&k) || self.union_aliases.contains_key(&k))
    }

    /// Whether `t`, read at `from`, names a `with` lib's enum.
    pub(crate) fn is_lib_enum(&self, t: &abi::Type, from: &Place) -> bool {
        let abi::Type::Named(r) = t else {
            return false;
        };
        let lib = self.lib_types.get(&r.path.segments.join("."));
        self.type_key(t, from).is_none() && lib.is_some_and(|(_, _, kind)| kind.is_none())
    }

    /// Whether `t`, read at `from`, is an enum, or a union of literals
    /// alone.
    pub(crate) fn is_unit_enum(&self, t: &abi::Type, from: &Place) -> bool {
        let unit = |t: &abi::Type| {
            matches!(t, abi::Type::Union(arms)
                if arms.iter().all(|a| matches!(a, abi::Type::Lit(_))))
        };
        unit(t)
            || self.type_key(t, from).is_some_and(|k| {
                self.enums.contains(&k) || self.union_aliases.get(&k).is_some_and(unit)
            })
    }

    fn resolves(&self, segs: &[String], from: &Place) -> Option<(Option<String>, Vec<String>)> {
        if self.hidden(segs) {
            return None;
        }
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

/// The warning for an alias the IR doesn't declare.
fn not_lowered(alias: &str, why: &str) -> String {
    format!("`type {alias}`: {why}, so the alias is not lowered")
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

/// What a type argument is the box of: [`boxed`], undone.
pub(crate) fn unboxed(t: abi::Type) -> abi::Type {
    use abi::Type as T;
    match t {
        T::ScalarBox(s) => T::Scalar(s),
        T::StrBox => T::Str,
        T::BigIntBox => T::BigInt,
        T::VecBox(e) => T::Vec(e),
        T::ArrBox(e) => T::Array(e),
        T::TupleBox(ts) => T::Tuple(ts),
        T::Nullable(t, n) => T::Nullable(Box::new(unboxed(*t)), n),
        t => t,
    }
}

pub(crate) use crate::ir::number_literal as num_literal;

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
    let mut all = abi::Scalar::ALL.into_iter();
    all.find(|s| s.typed_array() == Some(name))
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

/// Whether `e` declares nothing, and a reference to it is its literals:
/// a set an evaluated type left.
pub(crate) fn undeclared(e: &StringEnumDecl) -> bool {
    !literals(e).is_empty() && e.source == EnumSource::Evaluated
}

/// The string literals of `e`, each once.
pub(crate) fn literals(e: &StringEnumDecl) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for v in &e.variants {
        if !out.contains(&v.js_value) {
            out.push(v.js_value.clone());
        }
    }
    out
}
