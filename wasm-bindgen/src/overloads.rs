//! The variants of a callable: one binding per way of calling it.
//!
//! The IR states a callable as its overloads. Each overload's JS arguments
//! are given in arms (a `union` parameter in one per value arm of its
//! union), the product of the arms is the overload's bindings, bindings
//! that make the same call are one, and each is named for what it adds
//! beyond the primary: by parameter name where the primary lacks the
//! parameter, by type word where a sibling has the same parameter with
//! another type.

use std::collections::HashMap;

use proc_macro2::TokenStream;
use ts_gen_abi::ir::{
    Base, Class, JsEntries, Literal, Member, MemberKind, Param, Path, Scalar, Type,
};
use ts_gen_abi::naming::{self as shared, Slot};
use ts_gen_abi::resolve::{Context, Target, TypeDecl};

use crate::calls::Position;
use crate::names::At;
use crate::naming::to_snake_case;
use crate::types::{Pos, Unbound};
use crate::wrappers::Fill;
use crate::Gen;

/// An overload whose arms multiply past this many bindings takes each
/// parameter whole.
const LIMIT: usize = 64;

/// The name of a setter's value, in every binding of it.
const SETTER_PARAM: &str = "val";

/// One way a variant gives a JS argument.
#[derive(Clone)]
pub(crate) struct Arm {
    /// The type the JS call takes here, as the IR writes it: two arms of
    /// one type are one, and a sibling's arm of another type is named by
    /// [`Arm::word`].
    pub ty: Type,
    /// What names the arm beside a sibling's of another type, as a
    /// PascalCase chunk in Rust's vocabulary (`Str`, `Slice`, `JsValue`).
    pub word: String,
    pub given: Given,
}

/// What the caller of a variant gives for an argument.
#[derive(Clone)]
pub(crate) enum Given {
    /// A Rust parameter of this type.
    Param(TokenStream),
    /// Nothing: the call passes this constant, `null` included. The
    /// variant is then a wrapper around a private import, which takes the
    /// constant as a parameter of its own.
    Const(Literal),
    /// A dictionary of this type, which the wrapper passes a copy of
    /// with the fill's fields set, or makes.
    Filled(TokenStream, Fill),
}

impl Given {
    /// The type a caller of the binding gives here, where it gives
    /// anything: for a converted argument, the wrapper's own parameter.
    pub(crate) fn taken(&self) -> Option<TokenStream> {
        match self {
            Given::Filled(_, Fill { made: true, .. }) => None,
            Given::Param(ty) | Given::Filled(ty, _) => Some(ty.clone()),
            Given::Const(_) => None,
        }
    }
}

/// One JS argument of a variant.
#[derive(Clone)]
pub(crate) struct Arg {
    /// The parameter's name in the IR, or the one a constant stands in
    /// for.
    pub name: String,
    pub arm: Arm,
    /// A spread: the rest of the JS arguments.
    pub rest: bool,
}

impl Arg {
    pub(crate) fn constant(&self) -> Option<&Literal> {
        match &self.arm.given {
            Given::Const(value) => Some(value),
            Given::Param(_) | Given::Filled(..) => None,
        }
    }

    /// A constant that names its variant: any but `null`, which names
    /// its position, and the first a dictionary is filled with.
    fn tag(&self) -> Option<&Literal> {
        match &self.arm.given {
            Given::Filled(_, fill) => fill.fields.first().map(|(_, value)| value),
            _ => self.constant().filter(|l| **l != Literal::Null),
        }
    }

    /// Whether `other` is the same argument, as the IR types it or as
    /// Rust renders it.
    fn same(&self, other: &Arg) -> bool {
        let rendered = |a: &Arg| match &a.arm.given {
            Given::Param(ty) => ty.to_string(),
            Given::Const(value) => format!("{value:?}"),
            Given::Filled(ty, fill) => format!("{ty} {:?}", fill.fields),
        };
        // A view and a copy of the same slice are two calls.
        let view = |a: &Arg| matches!(bare(&a.arm.ty), Type::View { .. });
        self.name == other.name
            && self.rest == other.rest
            && self.constant() == other.constant()
            && (self.arm.ty == other.arm.ty
                || rendered(self) == rendered(other) && view(self) == view(other))
    }

    /// Whether `other` is the same parameter to a name: its name and its
    /// type less its empties.
    fn named_as(&self, other: &Arg) -> bool {
        self.name == other.name
            && self.rest == other.rest
            && bare(&self.arm.ty) == bare(&other.arm.ty)
    }
}

/// `t` without the empties written on it, which don't name a variant: an
/// omittable argument is the type of the one given.
fn bare(t: &Type) -> &Type {
    match t {
        Type::Nullable(t, _) => bare(t),
        t => t,
    }
}

/// Whether `a` and `b` make one JS call: a constructor's name tells its
/// key apart, not what it calls.
fn same_call(a: &Member, b: &Member) -> bool {
    let unnamed = |m: &Member| Member {
        kind: MemberKind::New(None),
        ..m.clone()
    };
    match (&a.kind, &b.kind) {
        (MemberKind::New(_), MemberKind::New(_)) => {
            ts_gen_abi::union::same_call(&unnamed(a), &unnamed(b))
        }
        _ => ts_gen_abi::union::same_call(a, b),
    }
}

/// One binding of a callable.
pub(crate) struct Variant<'m> {
    /// The overload it calls: its result, type parameters, doc and
    /// `throws` are the binding's.
    pub member: &'m Member,
    /// Its Rust name.
    pub name: String,
    /// Its JS arguments, in the call's order.
    pub args: Vec<Arg>,
}

impl<'a> Gen<'a> {
    /// An arm giving `ty` as a Rust parameter of type `rust`.
    pub(crate) fn arm(&self, ty: &Type, rust: TokenStream, cx: &Context<'_>) -> Arm {
        Arm {
            word: self.type_word(ty, cx),
            ty: ty.clone(),
            given: Given::Param(rust),
        }
    }

    /// The arms of the parameter `p`, written in `cx`: each way one
    /// variant gives it. `whole` asks for the parameter as one arm.
    ///
    /// This is the one place a parameter says how it is bound, and every
    /// rule that makes a parameter several bindings, or none, belongs
    /// here as an arm:
    ///
    /// * a type as its Rust parameter is [`Gen::arm`];
    /// * a `union` parameter is one arm per value arm of its union
    ///   ([`Gen::union_arms`]);
    /// * a constant passed in place of a Rust parameter (the `null` of a
    ///   `T!`, a literal arm of a union) is an arm whose
    ///   [`Given::Const`] holds the value. Its [`Arm::ty`] is the
    ///   `Type::Lit` of the value, and for `null` the parameter's type,
    ///   and its word is unused: the shared naming names a constant.
    ///   [`Gen::callable`] binds a variant holding one as a wrapper
    ///   around a private import;
    /// * a carrier (`Option<T>`) is an arm whose Rust type is the
    ///   carrier, under the parameter's own [`Arm::ty`].
    ///
    /// A constant the call's `@js(args)` template states is no
    /// parameter's: [`Gen::positions`] lists it among the arguments.
    pub(crate) fn arms(
        &self,
        p: &Param,
        whole: bool,
        cx: &Context<'_>,
        at: &At<'_>,
    ) -> Result<Vec<Arm>, Unbound> {
        if p.once {
            return Err(format!("the `@once` parameter `{}`", p.name));
        }
        if let Some(why) = self.unread_union(p, cx) {
            return Err(why);
        }
        // A `union` parameter of an enum binds each of its arms.
        if let Some(ty) = self.enum_union(&p.ty, cx).filter(|_| p.union && !whole) {
            // Its arms are absolute, and named as `cx` would write them.
            let p = Param { ty, ..p.clone() };
            return self.bound_arms(&p, whole, cx, at);
        }
        if matches!(self.symbols.empties(&p.ty, cx).0, Type::Union(_)) {
            return Err(crate::types::UNDECLARED.into());
        }
        self.bound_arms(p, whole, cx, at)
    }

    fn bound_arms(
        &self,
        p: &Param,
        whole: bool,
        cx: &Context<'_>,
        at: &At<'_>,
    ) -> Result<Vec<Arm>, Unbound> {
        if let Some(arms) = self.empty_arms(p, whole, cx, at) {
            return arms;
        }
        self.value_arms(&p.ty, p.union, whole, cx, at)
    }

    /// The arms of the parameter `p` of a setter or a factory, which
    /// writes a field: [`Gen::arms`], but the string literals of a
    /// `union` parameter's enum are no constants. A read of the field
    /// is the enum, so the first arm takes it, which holds each literal,
    /// and a read can be written back. A string beside them takes them
    /// all, and an enum of strings that is an arm.
    pub(crate) fn field_arms(
        &self,
        p: &Param,
        whole: bool,
        cx: &Context<'_>,
        at: &At<'_>,
    ) -> Result<Vec<Arm>, Unbound> {
        let arms = self.arms(p, whole, cx, at)?;
        let stringly = arms
            .iter()
            .any(|a| matches!(a.ty, Type::Str | Type::StrBox));
        let string = |t: &Type| matches!(t, Type::Lit(Literal::Str(_)));
        let strings = |a: &Arm| (self.enum_arms(&a.ty, cx)).is_some_and(|e| e.iter().all(string));
        let literal =
            |a: &Arm| matches!(a.given, Given::Const(Literal::Str(_))) || stringly && strings(a);
        if !arms.iter().any(literal) {
            return Ok(arms);
        }
        let mut arms: Vec<Arm> = arms.into_iter().filter(|a| !literal(a)).collect();
        if stringly {
            return Ok(arms);
        }
        let (bare, ..) = self.symbols.empties(&p.ty, cx);
        let enumeration = self.ty(&bare, cx, at, Pos::Arg)?;
        arms.insert(0, self.arm(&bare, enumeration, cx));
        Ok(arms)
    }

    /// What a read of the field the setter `set` of `class` writes is: the
    /// result of its getter, the class's own or one it inherits, readable
    /// from any context.
    fn field_read(&self, class: &Class, set: &Member, cx: &Context<'_>) -> Option<Type> {
        let name = crate::calls::js_name(set);
        let getter = |m: &&Member| {
            matches!(m.kind, MemberKind::Get(_))
                && m.is_static == set.is_static
                && crate::calls::js_name(m) == name
        };
        if let Some(m) = class.members.iter().find(getter) {
            return Some(self.symbols.absolute(&m.result, cx, &HashMap::new()));
        }
        class.extends.iter().find_map(|r| {
            let (_, TypeDecl::Class(parent)) = self.symbols.resolve_decl(&r.path, cx)? else {
                return None;
            };
            let inside = self.symbols.inside(&r.path, cx)?;
            self.field_read(parent, set, &inside.with_class(parent))
        })
    }

    /// The setters `bindings` of one field, which reads as `read`, where
    /// that is the enum of all they write and some write a string
    /// literal: those are variants of the enum, which one setter takes in
    /// their place, before the others. A string beside them takes them
    /// all, and a literal an enum beside it holds merges nothing.
    fn merge_literals(
        &self,
        bindings: &mut Vec<(usize, &Member, Vec<Arg>)>,
        read: &Type,
        cx: &Context<'_>,
        at: &At<'_>,
    ) {
        let any = Context::default();
        let Some(mut union) = self.enum_union(read, &any) else {
            return;
        };
        while let Type::Nullable(inner, _) = union {
            union = *inner;
        }
        let Type::Union(arms) = union else { return };
        let value = |b: &(usize, &Member, Vec<Arg>)| match &b.2[..] {
            [a] if a.constant().is_none() => {
                let (ty, ..) = self.symbols.empties(&a.arm.ty, cx);
                Some(self.symbols.absolute(&ty, cx, &HashMap::new()))
            }
            _ => None,
        };
        let Some(values) = bindings.iter().map(value).collect::<Option<Vec<Type>>>() else {
            return;
        };
        let flat = |t: &Type| self.enum_arms(t, &any).unwrap_or_else(|| vec![t.clone()]);
        let held: Vec<Type> = values
            .iter()
            .filter(|t| !matches!(t, Type::Lit(_)))
            .flat_map(flat)
            .collect();
        let literal_arm = |t: &Type| matches!(t, Type::Lit(Literal::Str(_)));
        let literal = |t: &Type| literal_arm(t) && !held.contains(t);
        let string = |t: &Type| matches!(t, Type::Str | Type::StrBox);
        // An enum of string literals stays a setter beside the merged one.
        let set = |t: &Type| !matches!(t, Type::Lit(_)) && flat(t).iter().all(literal_arm);
        let first = values.iter().position(literal);
        let Some(first) = first.or_else(|| values.iter().position(set)) else {
            return;
        };
        if held.iter().any(string) || values.iter().all(literal) {
            return;
        }
        let arms: Vec<Type> = arms.iter().flat_map(flat).collect();
        // A setter's other literal is written as the primitive it is.
        let written = values.iter().flat_map(|t| match t {
            Type::Lit(l) if !literal(t) => vec![ts_gen_abi::keyed::base(l)],
            t => flat(t),
        });
        let written: Vec<Type> = written.collect();
        if !written.iter().all(|t| arms.contains(t)) || !arms.iter().all(|t| written.contains(t)) {
            return;
        }
        let (bare, ..) = self.symbols.empties(read, &any);
        let Ok(enumeration) = self.ty(&bare, &any, at, Pos::Arg) else {
            return;
        };
        let (_, member, args) = &bindings[first];
        let arg = Arg {
            arm: self.arm(&bare, enumeration, cx),
            ..args[0].clone()
        };
        let merged = (usize::MAX, *member, vec![arg]);
        let mut held = values.iter().map(literal);
        bindings.retain(|_| !held.next().unwrap_or(false));
        bindings.insert(0, merged);
    }

    /// The JS arguments of `m`, in the call's order, each with its arms:
    /// its parameters, in order. `set` are the overloads it is one of,
    /// and `fields` says its parameters each write a field, as a
    /// setter's does.
    fn positions(
        &self,
        m: &Member,
        set: &[&Member],
        whole: bool,
        fields: bool,
        cx: &Context<'_>,
        at: &At<'_>,
    ) -> Result<Vec<Position>, Unbound> {
        let setter = matches!(m.kind, MemberKind::Set(_));
        // A `union` parameter no binding takes is the reason only where
        // no other argument, nor the result, nor what is thrown, is.
        let unread = |p: &Param| self.unread_union(p, cx).is_some();
        if let Some(union) = m.params.iter().find(|p| unread(p)) {
            let any = |p: &Param| match unread(p) {
                true => Param {
                    ty: Type::Any,
                    union: false,
                    ..p.clone()
                },
                false => p.clone(),
            };
            let rest = Member {
                params: m.params.iter().map(any).collect(),
                ..m.clone()
            };
            self.asked(|| {
                self.positions(&rest, set, whole, fields, cx, at)?;
                self.fails_after_result(m, cx, at)
            })?;
            return self.arms(union, whole, cx, at).map(|_| Vec::new());
        }
        if let Some(template) = m.meta.attrs.js.args() {
            let name = setter.then_some(SETTER_PARAM);
            return self.template(m, template, name, whole, cx, at);
        }
        let mut out = Vec::new();
        for p in &m.params {
            let name = match setter {
                true => SETTER_PARAM.to_string(),
                false => p.name.clone(),
            };
            let arms = match fields || setter {
                true => self.field_arms(p, whole, cx, at)?,
                false => self.arms(p, whole, cx, at)?,
            };
            out.push((name, arms, false));
        }
        self.fold_views(m, set, &mut out, cx);
        Ok(out)
    }

    /// The bindings of one overload: the product of its arguments' arms,
    /// an earlier argument's arms turning first.
    fn expand(
        &self,
        m: &Member,
        set: &[&Member],
        fields: bool,
        cx: &Context<'_>,
        at: &At<'_>,
    ) -> Result<Vec<Vec<Arg>>, Unbound> {
        let mut positions = self.positions(m, set, false, fields, cx, at)?;
        let product = positions
            .iter()
            .fold(1usize, |n, (_, arms, _)| n.saturating_mul(arms.len()));
        if product > LIMIT {
            let name = self.site.borrow().clone();
            let name = name.unwrap_or_else(|| m.kind.name().unwrap_or("new").to_string());
            self.warn(format!(
                "`{name}`: its `union` parameters expand to {product} bindings (above the \
                 {LIMIT}-binding limit), so each is taken whole"
            ));
            positions = self.positions(m, set, true, fields, cx, at)?;
        }
        let mut sigs: Vec<Vec<Arg>> = vec![Vec::new()];
        for (k, (name, arms, rest)) in positions.into_iter().enumerate() {
            let each = sigs.len();
            for (n, arm) in arms.into_iter().enumerate() {
                let arg = Arg {
                    name: name.clone(),
                    arm,
                    rest,
                };
                for i in 0..each {
                    match n {
                        0 => sigs[i].push(arg.clone()),
                        _ => {
                            let mut sig = sigs[i][..k].to_vec();
                            sig.push(arg.clone());
                            sigs.push(sig);
                        }
                    }
                }
            }
        }
        // A parameter's `null` arm follows every binding that gives it a
        // value, an earlier parameter's last.
        let nulls = |sig: &Vec<Arg>| -> Vec<bool> {
            let null = |a: &Arg| a.constant() == Some(&Literal::Null);
            sig.iter().map(null).collect()
        };
        sigs.sort_by_key(nulls);
        Ok(sigs)
    }

    /// The bindings of the overloads `set` of one callable, named from
    /// `base`, the primary first. An overload with a parameter the
    /// generator doesn't bind, and a binding `unbound` gives a reason
    /// for, is reported to `skipped` and names nothing.
    ///
    /// The setters of a field `class` reads as an enum take that enum
    /// for its string literals ([`Gen::merge_literals`]).
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn variants<'m>(
        &self,
        set: &[&'m Member],
        class: Option<&Class>,
        base: &str,
        cx: &Context<'_>,
        at: &At<'_>,
        unbound: &dyn Fn(&Variant<'m>) -> Option<Unbound>,
        skipped: &mut dyn FnMut(&'m Member, Unbound),
    ) -> Vec<Variant<'m>> {
        self.variants_of(set, class, base, false, cx, at, unbound, skipped)
    }

    /// [`Gen::variants`] of factories, whose parameters each write a
    /// field ([`Gen::field_arms`]).
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn field_variants<'m>(
        &self,
        set: &[&'m Member],
        class: Option<&Class>,
        base: &str,
        cx: &Context<'_>,
        at: &At<'_>,
        unbound: &dyn Fn(&Variant<'m>) -> Option<Unbound>,
        skipped: &mut dyn FnMut(&'m Member, Unbound),
    ) -> Vec<Variant<'m>> {
        self.variants_of(set, class, base, true, cx, at, unbound, skipped)
    }

    #[allow(clippy::too_many_arguments)]
    fn variants_of<'m>(
        &self,
        set: &[&'m Member],
        class: Option<&Class>,
        base: &str,
        fields: bool,
        cx: &Context<'_>,
        at: &At<'_>,
        unbound: &dyn Fn(&Variant<'m>) -> Option<Unbound>,
        skipped: &mut dyn FnMut(&'m Member, Unbound),
    ) -> Vec<Variant<'m>> {
        let setter = set.first().filter(|m| matches!(m.kind, MemberKind::Set(_)));
        // Every overload's arguments are read before any result is: an
        // enum of an argument is named ahead of a result's.
        let expand = |m: &&'m Member| {
            let cx = crate::generics::inside(cx, m);
            self.bound(|| self.expand(m, set, fields, &cx, at))
        };
        let expanded: Vec<_> = set.iter().map(expand).collect();
        // Each binding with its overload's place among those bound.
        let mut bindings: Vec<(usize, &'m Member, Vec<Arg>)> = Vec::new();
        let mut bound = 0;
        for (m, sigs) in set.iter().zip(expanded) {
            let sigs = match sigs {
                Ok(sigs) => sigs,
                Err(why) => {
                    skipped(m, why);
                    continue;
                }
            };
            let before = bindings.len();
            for args in sigs {
                let same = |(_, o, kept): &(usize, &Member, Vec<Arg>)| {
                    same_call(o, m)
                        && kept.len() == args.len()
                        && kept.iter().zip(&args).all(|(a, b)| a.same(b))
                };
                if bindings.iter().any(same) {
                    continue;
                }
                let v = Variant {
                    member: m,
                    name: base.to_string(),
                    args,
                };
                match unbound(&v) {
                    Some(why) => skipped(m, why),
                    None => bindings.push((bound, m, v.args)),
                }
            }
            if bindings.len() > before {
                bound += 1;
            }
        }
        if bindings.is_empty() {
            return Vec::new();
        }
        let read = setter
            .zip(class)
            .and_then(|(m, c)| self.field_read(c, m, cx));
        if let Some(read) = read {
            self.merge_literals(&mut bindings, &read, cx, at);
        }
        let tag =
            |args: &[Arg]| -> Vec<Literal> { args.iter().filter_map(Arg::tag).cloned().collect() };
        // A literal every binding passes names nothing.
        let tagged = bindings.iter().any(|b| tag(&b.2) != tag(&bindings[0].2));
        let mut groups: Vec<Vec<usize>> = Vec::new();
        for (i, b) in bindings.iter().enumerate() {
            let same = |g: &&mut Vec<usize>| !tagged || tag(&bindings[g[0]].2) == tag(&b.2);
            match groups.iter_mut().find(same) {
                Some(g) => g.push(i),
                None => groups.push(vec![i]),
            }
        }
        let mut names: Vec<(usize, String)> = Vec::new();
        let given = |i: usize| -> Vec<&Arg> {
            let given = |a: &&Arg| a.tag().is_none() || a.arm.given.taken().is_some();
            bindings[i].2.iter().filter(given).collect()
        };
        let primary_first = |mut group: Vec<usize>| {
            // The first overload's shortest binding takes the bare name,
            // or a shorter binding it extends.
            let first = bindings[group[0]].0;
            let of_first = group.iter().take_while(|i| bindings[**i].0 == first);
            let anchor = of_first.min_by_key(|i| given(**i).len()).copied();
            let extended = |i: &&usize| {
                let (short, long) = (given(**i), given(anchor.unwrap_or(**i)));
                short.len() < long.len() && short.iter().zip(&long).all(|(a, b)| a.named_as(b))
            };
            let primary = group
                .iter()
                .filter(extended)
                .min_by_key(|i| given(**i).len())
                .copied()
                .or(anchor);
            if let Some(at) = primary.and_then(|p| group.iter().position(|i| *i == p)) {
                group[..=at].rotate_right(1);
            }
            group
        };
        let groups: Vec<Vec<usize>> = groups.into_iter().map(primary_first).collect();
        let untagged = groups.iter().find(|g| tag(&bindings[g[0]].2).is_empty());
        let untagged = untagged.map(|g| g[0]);
        for group in groups {
            // A binding that fills a dictionary is named for what it
            // takes beyond the binding with the bare name, or beyond
            // nothing where no binding has it.
            let filled = |a: &Arg| matches!(a.arm.given, Given::Filled(..));
            let first = &bindings[group[0]].2;
            let filling = tagged
                && first.iter().any(filled)
                && first.iter().all(|a| filled(a) || a.tag().is_none());
            let beside = untagged.filter(|_| filling);
            let mut slots: Vec<Vec<Slot<'_>>> = beside
                .iter()
                .chain(&group)
                .map(|&i| {
                    let args = bindings[i].2.iter();
                    let cx = crate::generics::inside(cx, bindings[i].1);
                    args.flat_map(|a| {
                        let name = a.name.as_str();
                        let value = match a.constant() {
                            Some(Literal::Null) => Some(&Literal::Null),
                            _ => a.tag().filter(|_| tagged),
                        };
                        let constant = value.map(|value| Slot::Const { name, value });
                        // A filled dictionary is named by its literal and
                        // then, where the caller gives it, as a parameter.
                        // A key is the string it reads as, beside a string.
                        let key = ts_gen_abi::keyed::is_key(&self.symbols, bare(&a.arm.ty), &cx);
                        let param = a.arm.given.taken().map(|_| Slot::Param {
                            name,
                            ty: match key {
                                true => &Type::Str,
                                false => bare(&a.arm.ty),
                            },
                            // A spread is named as the list it spreads,
                            // so beside that list it is numbered.
                            rest: false,
                            // A setter's value has no name of its own to
                            // give an arm, nor has a factory's argument.
                            dictionary: setter.is_none()
                                && !fields
                                && !self.is_view(&a.arm.ty, &cx)
                                && shared::is_dictionary(&self.symbols, &a.arm.ty, &cx)
                                && self.has_fields(&a.arm.ty, &cx),
                        });
                        constant.into_iter().chain(param)
                    })
                    .collect()
                })
                .collect();
            if filling && beside.is_none() {
                slots.insert(0, Vec::new());
            }
            // The shared naming asks a type's word by the type alone:
            // each arm's is found by the type it names.
            let words: Vec<(&Type, &str)> = beside
                .iter()
                .chain(&group)
                .flat_map(|&i| &bindings[i].2)
                .map(|a| (bare(&a.arm.ty), a.arm.word.as_str()))
                .collect();
            let word = |t: &Type| {
                let own = words.iter().find(|(ty, _)| std::ptr::eq(*ty, t));
                let any = own.or_else(|| words.iter().find(|(ty, _)| *ty == t));
                any.map_or_else(|| shared::type_word(t), |(_, w)| w.to_string())
            };
            let named = shared::variant_names_with(base, &slots, &word);
            let named = &named[usize::from(filling)..];
            let recased = group.iter().zip(named).map(|(&i, name)| {
                let Some(suffix) = name.strip_prefix(base).filter(|s| !s.is_empty()) else {
                    return name.clone();
                };
                // Each tag is a word of its own, which the suffix runs
                // together: `AP` is `a_p`.
                let tags = bindings[i].2.iter().filter_map(Arg::tag);
                let tags = tags.filter(|_| tagged);
                let (mut words, mut rest) = (vec![base.to_string()], suffix);
                for l in tags {
                    let word = shared::type_word(&Type::Lit(l.clone()));
                    let Some(tail) = rest.strip_prefix(word.as_str()) else {
                        break;
                    };
                    rest = tail;
                    words.push(match l {
                        Literal::Str(s) => crate::naming::literal_snake(s),
                        Literal::Int(n) => crate::naming::number_literal_snake(*n as f64),
                        _ => to_snake_case(&word),
                    });
                }
                // The number that tells a name from another is a word too.
                let stem = rest.trim_end_matches(|c: char| c.is_ascii_digit());
                let number = &rest[stem.len()..];
                // A type's own number is of its word; a constant has none.
                let own = |a: &Arg| !a.arm.word.is_empty() && rest.ends_with(a.arm.word.as_str());
                let numbered = !number.is_empty()
                    && !bindings[i].2.iter().any(own)
                    && named
                        .iter()
                        .any(|n| Some(n.as_str()) == name.strip_suffix(number));
                let (rest, number) = match numbered {
                    true => (stem, number),
                    false => (rest, ""),
                };
                // A parameter and its type are two words, which the
                // suffix runs together too: `DF64` is `d_f64`.
                let mut rest = rest.to_string();
                let taken = |a: &&Arg| a.constant().is_none() && !a.arm.word.is_empty();
                for a in bindings[i].2.iter().filter(taken) {
                    let (name, ty) = (shared::pascal(&a.name), &a.arm.word);
                    rest = rest.replace(&format!("{name}{ty}"), &format!("{name}_{ty}"));
                }
                words.extend((!rest.is_empty()).then(|| to_snake_case(&rest)));
                words.extend((!number.is_empty()).then(|| number.to_string()));
                words.join("_")
            });
            let recased: Vec<String> = recased.collect();
            let recased = recased.into_iter();
            let recased = group.iter().zip(recased).map(|(&i, name)| {
                let only_null = crate::calls::only_null(base, &bindings[i].2);
                only_null.filter(|_| name == base).unwrap_or(name)
            });
            let recased: Vec<String> = recased.collect();
            names.extend(group.into_iter().zip(recased));
        }
        let mut bindings: Vec<Option<(usize, &'m Member, Vec<Arg>)>> =
            bindings.into_iter().map(Some).collect();
        names
            .into_iter()
            .filter_map(|(i, name)| {
                let (_, member, args) = bindings[i].take()?;
                Some(Variant { member, name, args })
            })
            .collect()
    }

    /// Whether the dictionary `t` has a field of its own, or no parent:
    /// one that only extends others is named as a class is.
    fn has_fields(&self, t: &Type, cx: &Context<'_>) -> bool {
        let Type::Named(r) = bare(t) else { return true };
        let own = |m: &Member| !matches!(m.kind, MemberKind::New(_));
        match self.symbols.resolve_decl(&r.path, cx) {
            Some((_, TypeDecl::Class(c))) => c.extends.is_empty() || c.members.iter().any(own),
            _ => true,
        }
    }

    /// What names `t`, written in `cx`, beside another type at the same
    /// parameter: the Rust lowering rather than the IR's spelling, as a
    /// PascalCase chunk.
    pub(crate) fn type_word(&self, t: &Type, cx: &Context<'_>) -> String {
        match t {
            Type::Str | Type::StrBox | Type::Lit(Literal::Str(_)) => "Str".into(),
            Type::Scalar(Scalar::Bool)
            | Type::ScalarBox(Scalar::Bool)
            | Type::Lit(Literal::Bool(_)) => "Bool".into(),
            Type::Scalar(Scalar::I53 | Scalar::U53)
            | Type::ScalarBox(Scalar::I53 | Scalar::U53)
            | Type::Lit(Literal::Int(_)) => "F64".into(),
            Type::Scalar(s) | Type::ScalarBox(s) => shared::pascal(s.name()),
            Type::BigInt | Type::BigIntBox => "BigInt".into(),
            Type::Buffer => "Buffer".into(),
            Type::Unit | Type::UnitBox => "Undefined".into(),
            Type::Array(_)
            | Type::ArrBox(_)
            | Type::Vec(_)
            | Type::VecBox(_)
            | Type::View { .. } => "Slice".into(),
            Type::Fn(_) => "Function".into(),
            Type::Future(..) => "Promise".into(),
            Type::Nullable(t, _) => self.type_word(t, cx),
            Type::Named(_) if self.is_view(t, cx) => "TypedArray".into(),
            Type::Named(r) => match self.symbols.resolve(&r.path, cx) {
                // An alias of anything but a declaration is named as
                // what it lowers to.
                Some(Target::Decl(_, TypeDecl::Alias(_))) => match self.symbols.head(t, cx) {
                    Type::Named(_) => path_word(&self.as_used(&r.path, cx)),
                    head => self.type_word(&head, cx),
                },
                _ => path_word(&self.as_used(&r.path, cx)),
            },
            _ => "JsValue".into(),
        }
    }

    /// The segments `cx` would write `path` by. A union's arm is given
    /// absolute, and is named without the namespaces it shares with its
    /// use: `C` beside `B` in `NS`, `NS.C` from outside.
    fn as_used(&self, path: &Path, cx: &Context<'_>) -> Vec<String> {
        let segments = &path.segments;
        let here = match &path.base {
            Base::Root => cx.module.is_none(),
            Base::Module(m) => cx.module == Some(m.as_str()),
            Base::Lexical | Base::Lib(..) => false,
        };
        let shared = cx.namespace.iter().zip(segments);
        let shared = shared.take_while(|(a, b)| **a == b.as_str()).count();
        let shared = shared.min(segments.len().saturating_sub(1));
        if !here || shared == 0 {
            return segments.clone();
        }
        let short = Path::new(&segments[shared..]);
        let names = |p: &Path| self.symbols.resolve_decl(p, cx).map(|(loc, _)| loc);
        match names(&short) == names(path) {
            true => short.segments,
            false => segments.clone(),
        }
    }
}

/// A path as one chunk that snake-cases segment by segment: `A.X` is
/// `a_x`, like its Rust path. A segment whose words PascalCase would run
/// together stays as written: `Guard_3_8B` is `guard3_8_b`.
fn path_word(segments: &[String]) -> String {
    let word = |s: &String| {
        let pascal = shared::pascal(s);
        match to_snake_case(&pascal) == to_snake_case(s) {
            true => pascal,
            false => s.clone(),
        }
    };
    let words: Vec<String> = segments.iter().map(word).collect();
    words.join("_")
}

/// The JS name of a member: what its overloads share. One keyed by a
/// well-known symbol is named for the symbol, as `iterator()` is.
pub(crate) fn js_name(m: &Member) -> &str {
    let js = &m.meta.attrs.js;
    let symbol = js
        .symbol()
        .filter(|_| matches!(m.kind, MemberKind::Method(_)));
    symbol.or(js.rename()).or(m.kind.name()).unwrap_or("")
}

#[cfg(test)]
mod tests {
    use crate::{rust, GenerateOptions};

    fn has(out: &str, item: &str) {
        assert!(out.contains(item), "no `{item}` in:\n{out}");
    }

    #[test]
    fn an_overload_is_named_by_the_parameter_it_adds_or_the_type_it_changes() {
        let out = rust(
            "ir 1;\nclass ArrayBuffer {}\nparse(input: str): f64;\nparse(input: ArrayBuffer): f64;\nparse(input: str, reviver: f64): f64;",
            &GenerateOptions::new(),
        );
        has(&out, "pub fn parse(input: &str) -> f64;");
        has(
            &out,
            "pub fn parse_with_array_buffer(input: &ArrayBuffer) -> f64;",
        );
        has(
            &out,
            "pub fn parse_with_reviver(input: &str, reviver: f64) -> f64;",
        );
    }

    #[test]
    fn each_literal_a_binding_hides_is_a_word_of_its_name() {
        let out = rust(
            "ir 1;\nenum X { @js(\"a\") A; @js(\"b\") B; Number(f64); }\nenum Y { @js(\"p\") P; Text(str); }\ng(x: union X, y: union Y);",
            &GenerateOptions::new(),
        );
        has(&out, "pub fn g(x: f64, y: &str);");
        has(&out, "pub fn g_a_p()");
        has(&out, "pub fn g_p(x: f64)");
        has(&out, "pub fn g_b(y: &str)");
        let out = rust(
            "ir 1;\nclass Guard_3_8B {}\nenum X { Text(str); Guard(Guard_3_8B); }\nf(x: union X);",
            &GenerateOptions::new(),
        );
        has(&out, "pub fn f_with_guard3_8_b(x: &Guard_3_8B);");
    }

    #[test]
    fn a_negative_constant_is_two_words_of_a_name() {
        let out = rust(
            "ir 1;\n@js(args = (-1)) f();\n@js(args = (200)) f();\nf();",
            &GenerateOptions::new(),
        );
        has(&out, "pub fn f_neg_1() {");
        has(&out, "pub fn f_200() {");
    }

    #[test]
    fn a_number_is_a_word_of_a_name_beside_a_constant() {
        let out = rust(
            "ir 1;\nenum E { A(i32[]); B(arr<str>); @js(\"k\") K; }\nf(a: union E?, b: union E!);",
            &GenerateOptions::new(),
        );
        has(&out, "pub fn f_with_a_slice_and_b_slice_2(");
        has(&out, "pub fn f_k_with_a_slice(a: Option<&[i32]>) {");
        has(&out, "pub fn f_k_with_a_slice_2(a: &[String]) {");
    }

    #[test]
    fn a_parameter_and_its_type_are_two_words_of_a_name() {
        let out = rust(
            "ir 1;\nenum E { A(i8); B(arr<str>); C(f64[]); }\nf(d: str, p: union E);\nf(d: f64, p: union E);",
            &GenerateOptions::new(),
        );
        has(
            &out,
            "pub fn f_with_d_str_and_p_slice(d: &str, #[wasm_bindgen(",
        );
        has(
            &out,
            "pub fn f_with_d_f64_and_p_slice(d: f64, #[wasm_bindgen(",
        );
    }

    #[test]
    fn a_unit_argument_names_its_overload_undefined() {
        let out = rust("ir 1;\nf(a: str);\nf(a: unit);", &GenerateOptions::new());
        has(&out, "pub fn f_with_undefined(a: Undefined);");
    }

    #[test]
    fn a_field_takes_its_literals_as_the_enum_it_reads() {
        let out = rust(
            "ir 1;\nclass Item {}\nenum Size { Item(Item); @js(\"auto\") Auto; }\nenum Text { @js(\"x\") X; Any(str); }\ninterface I { get s(): Size; set s(value: union Size); get t(): Text; set t(value: union Text); }",
            &GenerateOptions::new(),
        );
        has(&out, "pub fn set_s(this: &I, val: &Size);");
        has(&out, "pub fn set_s_with_item(this: &I, val: &Item);");
        has(&out, "pub fn set_t(this: &I, val: &str);");
    }

    #[test]
    fn the_setters_of_a_field_take_its_literals_as_the_enum_it_reads() {
        let out = rust(
            "ir 1;\nenum Code { @js(\"a\") A; @js(\"b\") B; }\nenum Digits { @js(\"auto\") Auto; Number(f64); }\nenum More { @js(\"a\") A; @js(\"b\") B; @js(\"z\") Z; Number(f64); }\ninterface I { get m(): Digits?; set m(value: f64); @js(name = \"m\", args = (\"auto\")) set mAuto(); get c(): More; set c(value: Code); @js(name = \"c\", args = (\"z\")) set cZ(); @js(name = \"c\", args = (1)) set c1(); get h(): Code; set h(value: Code); @js(name = \"h\", args = (\"a\")) set hA(); }\ninterface J extends I { set m(value: f64); @js(name = \"m\", args = (\"auto\")) set mAuto(); }",
            &GenerateOptions::new(),
        );
        has(&out, "pub fn set_m(this: &I, val: &Digits);");
        has(&out, "pub fn set_m_with_f64(this: &I, val: f64);");
        has(&out, "pub fn set_c(this: &I, val: &More);");
        // An enum of literals beside a literal of another kind is written
        // as the enum the field reads too.
        let out = rust(
            "ir 1;\nenum XY { @js(\"x\") X; @js(\"y\") Y; }\nenum Tog { Bool(bool); @js(\"x\") X; @js(\"y\") Y; }\nenum Nest { Bool(bool); XY(XY); }\ninterface T { get t(): Tog; set t(value: XY); @js(name = \"t\", args = (true)) set tTrue(); get n(): Nest; set n(value: XY); @js(name = \"n\", args = (true)) set nTrue(); }",
            &GenerateOptions::new(),
        );
        has(&out, "pub fn set_t(this: &T, val: &Tog);");
        has(&out, "pub fn set_t_with_xy(this: &T, val: XY);");
        has(&out, "pub fn set_t_with_bool(this: &T, val: bool);");
        has(&out, "pub fn set_n(this: &T, val: &Nest);");
        let out = rust(
            "ir 1;\nenum Code { @js(\"a\") A; @js(\"b\") B; }\nenum Digits { @js(\"auto\") Auto; Number(f64); }\nenum More { @js(\"a\") A; @js(\"b\") B; @js(\"z\") Z; Number(f64); }\ninterface I { get m(): Digits?; set m(value: f64); @js(name = \"m\", args = (\"auto\")) set mAuto(); get c(): More; set c(value: Code); @js(name = \"c\", args = (\"z\")) set cZ(); @js(name = \"c\", args = (1)) set c1(); get h(): Code; set h(value: Code); @js(name = \"h\", args = (\"a\")) set hA(); }\ninterface J extends I { set m(value: f64); @js(name = \"m\", args = (\"auto\")) set mAuto(); }",
            &GenerateOptions::new(),
        );
        has(&out, "pub fn set_c_with_code(this: &I, val: Code);");
        has(&out, "pub fn set_c_with_f64(this: &I, val: f64);");
        // A literal the enum beside it holds is written as a string.
        has(&out, "pub fn set_h(this: &I, val: Code);");
        has(&out, "pub fn set_h_with_str(this: &I, val: &str);");
        // A field a parent reads is read as the parent does.
        has(&out, "pub fn set_m(this: &J, val: &Digits);");
    }

    #[test]
    fn a_string_beside_an_enum_of_strings_is_the_one_setter() {
        let out = rust(
            "ir 1;\nenum Base { @js(\"\") Empty; @js(\"on\") On; }\nenum Fill { Base(Base); Text(str); }\ninterface I { get a(): Fill; set a(value: union Fill); }",
            &GenerateOptions::new(),
        );
        has(&out, "pub fn set_a(this: &I, val: &str);");
        assert!(!out.contains("set_a_with_str"), "{out}");
    }

    #[test]
    fn the_string_literals_of_a_union_parameter_s_enum_are_its_constants() {
        let ir = "ir 1;\nenum Fill { @js(\"\") Empty; @js(\"on\") On; Text(str); }\nenum Level { @js(\"\") Empty; @js(\"on\") On; Number(f64); }\nenum Both { @js(\"\") Empty; @js(\"on\") On; H(H); @js(\"z\") Z; }\n\
                  class H { static make(fill: union Fill): H; take(level: union Level); both(x: union Both); }";
        let out = rust(ir, &GenerateOptions::new());
        has(&out, "pub fn make(fill: &str) -> H;");
        has(&out, "pub fn make_empty() -> H {");
        has(&out, "pub fn make_on() -> H {");
        has(&out, "pub fn take(this: &H, level: f64);");
        has(&out, "pub fn take_empty(&self) {");
        has(&out, "pub fn take_on(&self) {");
        has(&out, "pub fn both(this: &H, x: &H);");
        has(&out, "pub fn both_z(&self) {");
        assert!(!out.contains("_with_"), "{out}");
        assert_eq!(out.matches("fn both_on(").count(), 1, "{out}");
    }

    #[test]
    fn a_literal_beside_an_enum_holding_a_string_is_set_as_a_string() {
        let out = rust(
            "ir 1;\nenum Duration { Text(str); Number(f64); }\nenum Delay { Text(str); Number(f64); @js(\"[dynamic]\") Dynamic; }\ninterface R { get delay(): Delay; set delay(value: Duration); @js(name = \"delay\", args = (\"[dynamic]\")) set delayDynamic(); }",
            &GenerateOptions::new(),
        );
        has(&out, "pub fn set_delay(this: &R, val: &Duration);");
        has(&out, "pub fn set_delay_with_str(this: &R, val: &str);");
        assert!(!out.contains("set_delay_dynamic"), "{out}");
    }

    #[test]
    fn the_number_a_type_is_named_with_is_no_word_of_its_own() {
        let out = rust(
            "ir 1;\nclass Exc {}\nclass Exc2 {}\ninterface Span { record(e: str); record(e: Exc); record(e: Exc2); }",
            &GenerateOptions::new(),
        );
        has(&out, "pub fn record_with_exc(this: &Span, e: &Exc);");
        has(&out, "pub fn record_with_exc2(this: &Span, e: &Exc2);");
    }

    #[test]
    fn a_shorter_binding_the_first_overload_extends_takes_the_bare_name() {
        let out = rust(
            "ir 1;\nclass Cond {}\nclass Opts {}\nclass Store { get(key: str, options: Cond): f64; get(key: str): f64; get(key: str, options: Opts): f64; put(key: str, value: str); put(entries: f64); }",
            &GenerateOptions::new(),
        );
        has(&out, "pub fn get(this: &Store, key: &str) -> f64;");
        has(
            &out,
            "pub fn get_with_cond(this: &Store, key: &str, options: &Cond) -> f64;",
        );
        has(
            &out,
            "pub fn get_with_opts(this: &Store, key: &str, options: &Opts) -> f64;",
        );
        has(&out, "pub fn put(this: &Store, key: &str, value: &str);");
        has(&out, "pub fn put_with_entries(this: &Store, entries: f64);");
    }

    #[test]
    fn overloads_rust_renders_alike_are_one_binding() {
        let out = rust(
            "ir 1;\nclass A { on(cb: f16); on(cb: f64); }",
            &GenerateOptions::new(),
        );
        has(&out, "pub fn on(this: &A, cb: f64);");
        assert!(!out.contains("on_with"), "{out}");
    }

    #[test]
    fn a_base_that_reads_with_continues_with_and() {
        let out = rust(
            "ir 1;\nclass A { with(fields: f64): A; with(fields: f64, options: f64): A; }",
            &GenerateOptions::new(),
        );
        has(
            &out,
            "pub fn with_and_options(this: &A, fields: f64, options: f64) -> A;",
        );
    }

    #[test]
    fn a_key_is_named_as_the_string_it_reads_as() {
        let ir = "ir 1;\ninterface Ev { get a(): f64; }\ninterface M { get open(): Ev; }\ninterface O { get once(): bool; }\ninterface X {\n  on<K in keyof M>(type: K, listener: fn(M[K] = Ev) -> Any) throws;\n  on<K in keyof M>(type: K, listener: fn(M[K] = Ev) -> Any, options: bool) throws;\n  on(type: str, listener: O) throws;\n  on(type: str, listener: O, options: bool) throws;\n}";
        let out = rust(ir, &GenerateOptions::new());
        for name in [
            "on",
            "on_with_options",
            "on_with_o",
            "on_with_o_and_options",
        ] {
            assert!(out.contains(&format!("pub fn {name}(")), "{name}: {out}");
        }
        assert!(!out.contains("_with_k"), "{out}");
    }

    #[test]
    fn a_qualified_type_is_named_by_its_path() {
        let out = rust(
            "ir 1;\nnamespace NS { class X {} }\nclass X {}\nf(x: X);\nf(x: NS.X);",
            &GenerateOptions::new(),
        );
        has(&out, "pub fn f_with_ns_x(x: &ns::X);");
    }

    #[test]
    fn a_union_arm_is_named_as_its_use_would_write_it() {
        let out = rust(
            "ir 1;\nnamespace NS { class B {} class C {} enum BC { B(B); C(C); } f(p: union BC); namespace In { g(p: union BC); } }\nh(p: union NS.BC);",
            &GenerateOptions::new(),
        );
        has(&out, "pub fn f_with_c(p: &C);");
        has(&out, "pub fn g_with_c(p: &super::C);");
        has(&out, "pub fn h_with_ns_c(p: &ns::C);");
    }

    #[test]
    fn a_named_constructor_making_an_earlier_ones_call_is_dropped() {
        let out = rust(
            "ir 1;\nclass C { new a(x: str); new b(x: str) throws; new c(x: f64); }",
            &GenerateOptions::new(),
        );
        has(&out, "pub fn new(x: &str) -> C;");
        has(&out, "pub fn new_with_f64(x: f64) -> C;");
        assert_eq!(
            out.matches("#[wasm_bindgen(constructor").count(),
            2,
            "{out}"
        );
    }

    #[test]
    fn a_method_keyed_by_a_symbol_is_named_for_the_symbol() {
        let out = rust(
            "ir 1;\nclass C { @js(symbol = iterator) a(): Iterator<str>; @js(symbol = hasInstance) b(x: Any): bool; }",
            &GenerateOptions::new(),
        );
        has(&out, "#[wasm_bindgen(method, js_name = \"[Symbol.iterator]\")]\n    pub fn iterator(this: &C) -> Iterator<JsString>;");
        has(&out, "#[wasm_bindgen(method, js_name = \"[Symbol.hasInstance]\")]\n    pub fn has_instance(this: &C, x: &JsValue) -> bool;");
        has(&out, "scan(self.iterator(), ");
    }
}
