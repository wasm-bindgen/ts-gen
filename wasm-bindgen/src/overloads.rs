//! The variants of a callable: one binding per way of calling it.
//!
//! The IR states a callable as its overloads. Each overload's JS arguments
//! are given in arms (a parameter of a payload enum in one per value arm
//! of it), the product of the arms is the overload's bindings, bindings
//! that make the same call are one, and each is named for what it adds
//! beyond the primary: by parameter name where the primary lacks the
//! parameter, by type word where a sibling has the same parameter with
//! another type.

use proc_macro2::TokenStream;
use ts_gen_abi::ir::{
    Base, Bound, JsEntries, Literal, Member, MemberKind, Param, Path, Scalar, Type, TypeParam,
};
use ts_gen_abi::naming::{self as shared, Slot};
use ts_gen_abi::resolve::{Context, Target, TypeDecl};

use crate::calls::Position;
use crate::names::At;
use crate::naming::{rustify, Kind};
use crate::types::Unbound;
use crate::wrappers::Fill;
use crate::Gen;

/// An overload whose arms multiply past this many bindings takes each
/// enum whole, and a dictionary's factory each argument as one type.
pub(crate) const LIMIT: usize = 64;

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
    /// A literal arm of a parameter's enum, whose constant names its
    /// binding as any literal arm's does, even where every binding passes
    /// it.
    pub literal: bool,
    /// The enum whole beside its arms, which an overload drops before
    /// taking every enum whole past [`LIMIT`].
    pub held: bool,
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
    /// Nothing: the call passes `undefined`, which names no variant.
    Undefined,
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
            Given::Const(_) | Given::Undefined => None,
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
            Given::Param(_) | Given::Undefined | Given::Filled(..) => None,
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
            Given::Undefined => "undefined".to_string(),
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

    /// Whether `other` is given as this is, under any name.
    fn given_as(&self, other: &Arg) -> bool {
        self.same(&Arg {
            name: self.name.clone(),
            ..other.clone()
        })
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
    /// Whether each takes its parameter as one arm, an enum whole.
    pub whole: bool,
    /// The keyed overload it stands in for, with that one's arguments: an
    /// overload of any string given as the key read erased is, whose
    /// binding the keyed one's `_typed` twin wraps.
    pub keyed: Option<(&'m Member, Vec<Arg>)>,
}

impl<'a> Gen<'a> {
    /// An arm giving `ty` as a Rust parameter of type `rust`.
    pub(crate) fn arm(&self, ty: &Type, rust: TokenStream, cx: &Context<'_>) -> Arm {
        Arm {
            word: self.type_word(ty, cx),
            ty: ty.clone(),
            given: Given::Param(rust),
            literal: false,
            held: false,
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
    /// * a parameter of an enum with a value arm is one arm per arm of
    ///   the enum ([`Gen::union_arms`]), however the enum is named;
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
        if let Some(ty) = self.arm_union(&p.ty, cx).filter(|_| !whole) {
            // Its arms are absolute, and named as `cx` would write them.
            let each = Param { ty, ..p.clone() };
            let mut arms = self.bound_arms(&each, cx, at)?;
            // The enum itself, where the program can hold one: before its
            // arms, where it keeps the bare name.
            if self.takes_whole(&p.ty, cx) {
                let given = |a: &Arm| matches!(a.given, Given::Param(_));
                let held = self.bound_arms(p, cx, at)?.into_iter().filter(given);
                let held = held.map(|a| Arm { held: true, ..a });
                arms.splice(0..0, held).for_each(drop);
            }
            return Ok(arms);
        }
        if matches!(self.symbols.empties(&p.ty, cx).0, Type::Union(_)) {
            return Err(crate::types::UNDECLARED.into());
        }
        self.bound_arms(p, cx, at)
    }

    fn bound_arms(&self, p: &Param, cx: &Context<'_>, at: &At<'_>) -> Result<Vec<Arm>, Unbound> {
        if let Some(arms) = self.empty_arms(p, cx, at) {
            return arms;
        }
        self.value_arms(&p.ty, cx, at)
    }

    /// The JS arguments of `m`, in the call's order, each with its arms:
    /// its parameters, in order. `set` are the overloads it is one of,
    /// and `whole` takes each parameter as one arm.
    fn positions(
        &self,
        m: &Member,
        set: &[&Member],
        whole: bool,
        cx: &Context<'_>,
        at: &At<'_>,
    ) -> Result<Vec<Position>, Unbound> {
        let setter = matches!(m.kind, MemberKind::Set(_));
        // A rest parameter is spread, as a template spreads it.
        let rest = m.params.last().is_some_and(|p| p.rest);
        if rest || m.meta.attrs.js.args().is_some() {
            let name = setter.then_some(SETTER_PARAM);
            let (mut out, passed) = self.template(m, &m.args(), name, whole, cx, at)?;
            self.copies(m, set, &mut out, &passed, cx, at)?;
            return Ok(out);
        }
        let mut out = Vec::new();
        for p in &m.params {
            let name = match setter {
                true => SETTER_PARAM.to_string(),
                false => p.name.clone(),
            };
            out.push((name, self.arms(p, whole, cx, at)?, false));
        }
        let passed: crate::calls::Passed = (0..out.len()).map(|i| (i, i)).collect();
        self.copies(m, set, &mut out, &passed, cx, at)?;
        self.fold_views(m, set, &mut out, whole, cx, at)?;
        Ok(out)
    }

    /// The bindings of one overload: the product of its arguments' arms,
    /// an earlier argument's arms turning first. Past [`LIMIT`] of them,
    /// as where `whole` asks, each parameter is one arm, which the
    /// result says.
    fn expand(
        &self,
        m: &Member,
        set: &[&Member],
        mut whole: bool,
        cx: &Context<'_>,
        at: &At<'_>,
    ) -> Result<(Vec<Vec<Arg>>, bool), Unbound> {
        let mut positions = self.positions(m, set, whole, cx, at)?;
        let product = |positions: &[Position], held: bool| {
            let count = |arms: &Vec<Arm>| arms.iter().filter(|a| held || !a.held).count();
            (positions.iter()).fold(1usize, |n, (_, arms, _)| n.saturating_mul(count(arms)))
        };
        let name = || {
            let name = self.site.borrow().clone();
            name.unwrap_or_else(|| m.kind.name().unwrap_or("new").to_string())
        };
        let (product, arms) = (product(&positions, true), product(&positions, false));
        if product > LIMIT && arms <= LIMIT && !whole {
            self.warn(format!(
                "`{}`: its parameters' arms and their enums expand to {product} bindings \
                 (above the {LIMIT}-binding limit), so no enum is taken whole beside its arms",
                name()
            ));
            positions
                .iter_mut()
                .for_each(|(_, arms, _)| arms.retain(|a| !a.held));
        } else if product > LIMIT && !whole {
            let name = name();
            self.warn(format!(
                "`{name}`: its parameters' arms expand to {product} bindings (above the \
                 {LIMIT}-binding limit), so each enum is taken whole"
            ));
            whole = true;
            positions = self.positions(m, set, whole, cx, at)?;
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
        Ok((sigs, whole))
    }

    /// The bindings of the overloads `set` of one callable, named from
    /// `base`, the primary first. An overload with a parameter the
    /// generator doesn't bind, and a binding `unbound` gives a reason
    /// for, is reported to `skipped` and names nothing.
    pub(crate) fn variants<'m>(
        &self,
        set: &[&'m Member],
        base: &str,
        cx: &Context<'_>,
        at: &At<'_>,
        unbound: &dyn Fn(&Variant<'m>) -> Option<Unbound>,
        skipped: &mut dyn FnMut(&'m Member, Unbound),
    ) -> Vec<Variant<'m>> {
        self.variants_of(set, base, None, cx, at, unbound, skipped)
    }

    /// [`Gen::variants`] of a dictionary's setters and factories, whose
    /// argument writes a field and names no dictionary. `whole` says
    /// which take each parameter as one arm.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn field_variants<'m>(
        &self,
        set: &[&'m Member],
        base: &str,
        whole: &dyn Fn(&Member) -> bool,
        cx: &Context<'_>,
        at: &At<'_>,
        unbound: &dyn Fn(&Variant<'m>) -> Option<Unbound>,
        skipped: &mut dyn FnMut(&'m Member, Unbound),
    ) -> Vec<Variant<'m>> {
        self.variants_of(set, base, Some(whole), cx, at, unbound, skipped)
    }

    #[allow(clippy::too_many_arguments)]
    fn variants_of<'m>(
        &self,
        set: &[&'m Member],
        base: &str,
        fields: Option<&dyn Fn(&Member) -> bool>,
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
            let whole = fields.is_some_and(|whole| whole(m));
            self.bound(|| self.expand(m, set, whole, &cx, at))
        };
        let expanded: Vec<_> = set.iter().map(expand).collect();
        // Each binding with its overload's place among those bound.
        let mut bindings: Vec<(usize, &'m Member, Vec<Arg>)> = Vec::new();
        let mut bound = 0;
        let mut wholes: Vec<&'m Member> = Vec::new();
        // The keyed bindings another overload's stands in for, by place.
        let mut keyed: Vec<(usize, &'m Member, Vec<Arg>)> = Vec::new();
        let key = |m: &Member| {
            let key = |p: &TypeParam| matches!(p.bound, Some(Bound::KeyOf(_)));
            m.tparams.iter().any(key)
        };
        for (m, sigs) in set.iter().zip(expanded) {
            let sigs = match sigs {
                Ok((sigs, whole)) => {
                    wholes.extend(whole.then_some(*m));
                    sigs
                }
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
                // A lookup read erased holds of a key alone: the overload
                // of any string is the binding, in the keyed one's place.
                let erased = |(at, (_, o, kept)): (usize, &(usize, &Member, Vec<Arg>))| {
                    let stands = key(o)
                        && !key(m)
                        && same_call(o, m)
                        && kept.len() == args.len()
                        && kept.iter().zip(&args).all(|(a, b)| a.given_as(b));
                    stands.then_some(at)
                };
                let erased = bindings.iter().enumerate().find_map(erased);
                if erased.is_none() && bindings.iter().any(same) {
                    continue;
                }
                let v = Variant {
                    member: m,
                    name: base.to_string(),
                    args,
                    whole: wholes.iter().any(|w| std::ptr::eq(*w, *m)),
                    keyed: None,
                };
                match (unbound(&v), erased) {
                    (Some(_), Some(_)) => {}
                    (Some(why), None) => skipped(m, why),
                    (None, Some(at)) => {
                        let place = bindings[at].0;
                        let (_, o, kept) = std::mem::replace(&mut bindings[at], (place, m, v.args));
                        keyed.push((at, o, kept));
                    }
                    (None, None) => bindings.push((bound, m, v.args)),
                }
            }
            if bindings.len() > before {
                bound += 1;
            }
        }
        if bindings.is_empty() {
            return Vec::new();
        }
        // A view beside a slice of another element at its parameter, a
        // view or a copy, is named by its own: one alone is the slice of
        // its parameter.
        let element = |a: &Arg, copy: bool| match bare(&a.arm.ty) {
            Type::View { elem, .. } => Some((**elem).clone()),
            Type::Vec(elem) if copy => Some((**elem).clone()),
            _ => None,
        };
        let slices: Vec<(String, Type)> = (bindings.iter().flat_map(|b| &b.2))
            .filter_map(|a| Some((a.name.clone(), element(a, true)?)))
            .collect();
        for a in bindings.iter_mut().flat_map(|b| &mut b.2) {
            // The buffer's own argument, folded over its bytes' view, is
            // an element beside the others and keeps its own word.
            let other = |elem: &Type| {
                *elem != Type::Buffer && slices.iter().any(|(n, e)| *n == a.name && e != elem)
            };
            if let Some(elem) = element(a, false).filter(other) {
                a.arm.word = format!("{}Slice", self.type_word(&elem, cx));
            }
        }
        let tag =
            |args: &[Arg]| -> Vec<Literal> { args.iter().filter_map(Arg::tag).cloned().collect() };
        // A literal every binding passes names nothing, but for a literal
        // arm of a parameter's enum.
        let literal = |b: &(usize, &Member, Vec<Arg>)| b.2.iter().any(|a| a.arm.literal);
        let tagged = bindings.iter().any(|b| tag(&b.2) != tag(&bindings[0].2))
            || bindings.iter().any(literal);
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
                                && fields.is_none()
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
                        Literal::Float(n) => crate::naming::number_literal_snake(n.0),
                        _ => rustify(Kind::Value, &word),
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
                words.extend((!rest.is_empty()).then(|| rustify(Kind::Value, &rest)));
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
                let whole = wholes.iter().any(|w| std::ptr::eq(*w, member));
                let of = keyed.iter().position(|k| k.0 == i);
                let keyed = of.map(|at| keyed.swap_remove(at));
                Some(Variant {
                    member,
                    name,
                    args,
                    whole,
                    keyed: keyed.map(|(_, o, args)| (o, args)),
                })
            })
            .collect()
    }

    /// Whether the dictionary `t` has a field of its own, or no parent:
    /// one that only extends others is named as a class is.
    fn has_fields(&self, t: &Type, cx: &Context<'_>) -> bool {
        let Type::Named(r) = bare(t) else { return true };
        let own = |m: &Member| !matches!(m.kind, MemberKind::New(_) | MemberKind::Const(..));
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
            | Type::Lit(Literal::Int(_) | Literal::Float(_)) => "F64".into(),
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
        match rustify(Kind::Value, &pascal) == rustify(Kind::Value, s) {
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
    fn a_constant_is_no_field_of_a_dictionary_that_only_extends() {
        let out = rust(
            "ir 1;\ninterface Base { @js(object) new(); get a(): str?; set a(value: str); }\ninterface Only extends Base { @js(object) new(); static const K: u8 = 1; }\nclass C { f(a: str); f(a: Only); }",
            &GenerateOptions::new(),
        );
        has(&out, "pub fn f_with_only(this: &C, a: &Only);");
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
            "ir 1;\nenum X { @js(\"a\") A; @js(\"b\") B; Number(f64); }\nenum Y { @js(\"p\") P; Text(str); }\ng(x: X, y: Y);",
            &GenerateOptions::new(),
        );
        has(&out, "pub fn g(x: f64, y: &str);");
        has(&out, "pub fn g_a_p()");
        has(&out, "pub fn g_p(x: f64)");
        has(&out, "pub fn g_b(y: &str)");
        let out = rust(
            "ir 1;\nclass Guard_3_8B {}\nenum X { Text(str); Guard(Guard_3_8B); }\nf(x: X);",
            &GenerateOptions::new(),
        );
        has(&out, "pub fn f_with_guard_3_8b(x: &Guard38b);");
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
            "ir 1;\nenum E { A(i32[]); B(arr<str>); @js(\"k\") K; }\nf(a: E?, b: E!);",
            &GenerateOptions::new(),
        );
        has(&out, "pub fn f_with_a_slice_and_b_slice_2(");
        has(&out, "pub fn f_k_with_a_slice(a: Option<&[i32]>) {");
        has(&out, "pub fn f_k_with_a_slice_2(a: &[String]) {");
    }

    #[test]
    fn views_of_one_parameter_are_named_by_their_elements() {
        let out = rust(
            "ir 1;\nclass Gl { load(data: buffer!, usage: u32); load(data: *u8[], usage: u32); \
             load(data: *f32[], usage: u32); load(data: *u8[], usage: u32, at: f64); \
             load(data: *f32[], usage: u32, at: f64); read(into: buffer); read(into: *mut u16[]); \
             fill(into: *mut u8[]); fill(into: *mut u16[]); }",
            &GenerateOptions::new(),
        );
        for name in [
            "load_with_u8_slice",
            "load_with_f32_slice",
            "load_with_u8_slice_and_at",
            "load_with_f32_slice_and_at",
            // One view is the slice of its parameter, as it was.
            "read_with_slice",
            "fill",
            "fill_with_u16_slice",
        ] {
            has(&out, &format!("pub fn {name}("));
        }
        has(&out, "data: &[f32],");
        has(&out, "into: &mut [u16]);");
        // Beside a copy of another element it is named by its own, and
        // beside one of the same it is the slice.
        let out = rust(
            "ir 1;\nf(data: u8[]);\nf(data: *u16[]);\ng(data: u8[]);\ng(data: *u8[]);",
            &GenerateOptions::new(),
        );
        has(
            &out,
            "pub fn f(#[wasm_bindgen(slice = \"copy\")] data: &[u8]);",
        );
        has(
            &out,
            "pub fn f_with_u16_slice(#[wasm_bindgen(slice = \"view\")] data: &[u16]);",
        );
        has(
            &out,
            "pub fn g_with_slice(#[wasm_bindgen(slice = \"view\")] data: &[u8]);",
        );
    }

    #[test]
    fn a_buffer_s_folded_view_keeps_its_name_beside_another_element() {
        let out = rust(
            "ir 1;\nclass Gl { load(size: f64, usage: u32); load(data: buffer!, usage: u32); \
             load(data: *u8[], usage: u32); load(data: *f32[], usage: u32); }",
            &GenerateOptions::new().experimental_generic_mono(true),
        );
        has(&out, "pub fn load_with_buffer(");
        has(&out, "pub fn load_with_f32_slice(");
        assert!(!out.contains("buffer_slice"), "{out}");
    }

    #[test]
    fn a_parameter_and_its_type_are_two_words_of_a_name() {
        let out = rust(
            "ir 1;\nenum E { A(i8); B(arr<str>); C(f64[]); }\nf(d: str, p: E);\nf(d: f64, p: E);",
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
    fn a_setter_binds_each_arm_as_a_method_does() {
        let out = rust(
            "ir 1;\nclass Item {}\nenum Size { Item(Item); @js(\"auto\") Auto; }\nenum Text { @js(\"x\") X; Any(str); }\nenum Fill { @js(\"a\") A; @js(\"b\") B; Number(f64); }\ninterface I { get s(): Size; set s(value: Size); get t(): Text; set t(value: Text); get c(): Fill; set c(value: Fill); m(value: Fill); }",
            &GenerateOptions::new(),
        );
        // The getter reads the enum, so a program can hold one to write,
        // under the bare name.
        has(&out, "pub fn set_s(this: &I, val: &Size);");
        has(&out, "pub fn set_s_with_item(this: &I, val: &Item);");
        has(&out, "pub fn set_s_auto(&self) {");
        has(&out, "pub fn set_t(this: &I, val: &Text);");
        has(&out, "pub fn set_t_with_str(this: &I, val: &str);");
        has(&out, "pub fn set_t_x(&self) {");
        has(&out, "pub fn set_c(this: &I, val: &Fill);");
        has(&out, "pub fn set_c_with_f64(this: &I, val: f64);");
        has(&out, "pub fn set_c_a(&self) {");
        has(&out, "pub fn set_c_b(&self) {");
        has(&out, "pub fn m(this: &I, value: &Fill);");
        has(&out, "pub fn m_with_f64(this: &I, value: f64);");
        has(&out, "pub fn m_a(&self) {");
        has(&out, "pub fn m_b(&self) {");
    }

    #[test]
    fn a_literal_a_setter_writes_is_a_constant_beside_its_other_setters() {
        let out = rust(
            "ir 1;\nenum Code { @js(\"a\") A; @js(\"b\") B; }\nenum Digits { @js(\"auto\") Auto; Number(f64); }\nenum More { @js(\"a\") A; @js(\"b\") B; @js(\"z\") Z; Number(f64); }\ninterface I { get m(): Digits?; set m(value: f64); @js(name = \"m\", args = (\"auto\")) set mAuto(); get c(): More; set c(value: Code); @js(name = \"c\", args = (\"z\")) set cZ(); @js(name = \"c\", args = (1)) set c1(); }\ninterface J extends I { set m(value: f64); @js(name = \"m\", args = (\"auto\")) set mAuto(); }",
            &GenerateOptions::new(),
        );
        has(&out, "pub fn set_m(this: &I, val: f64);");
        has(&out, "pub fn set_m_auto(&self) {");
        has(&out, "pub fn set_c(this: &I, val: Code);");
        has(&out, "pub fn set_c_z(&self) {");
        has(&out, "pub fn set_c_1(&self) {");
        has(&out, "pub fn set_m(this: &J, val: f64);");
        // No setter takes the enum the field reads, nor a literal's
        // primitive.
        let out = rust(
            "ir 1;\nenum XY { @js(\"x\") X; @js(\"y\") Y; }\nenum Tog { Bool(bool); @js(\"x\") X; @js(\"y\") Y; }\ninterface T { get t(): Tog; set t(value: XY); @js(name = \"t\", args = (true)) set tTrue(); }",
            &GenerateOptions::new(),
        );
        has(&out, "pub fn set_t(this: &T, val: Xy);");
        has(
            &out,
            "pub fn set_t_true(&self) {\n        self.__set_t_true(true)\n    }",
        );
        assert!(
            !out.contains("&Tog") && !out.contains("pub fn set_t_with"),
            "{out}"
        );
    }

    #[test]
    fn an_enum_of_strings_that_is_an_arm_is_taken_as_itself() {
        let out = rust(
            "ir 1;\nenum Base { @js(\"\") Empty; @js(\"on\") On; }\nenum Fill { Base(Base); Text(str); }\ninterface I { get a(): Fill; set a(value: Fill); }",
            &GenerateOptions::new(),
        );
        has(&out, "pub fn set_a(this: &I, val: &Fill);");
        has(&out, "pub fn set_a_with_base(this: &I, val: Base);");
        has(&out, "pub fn set_a_with_str(this: &I, val: &str);");
    }

    #[test]
    fn the_string_literals_of_a_union_parameter_s_enum_are_its_constants() {
        let ir = "ir 1;\nenum Fill { @js(\"\") Empty; @js(\"on\") On; Text(str); }\nenum Level { @js(\"\") Empty; @js(\"on\") On; Number(f64); }\nenum Both { @js(\"\") Empty; @js(\"on\") On; H(H); @js(\"z\") Z; }\n\
                  class H { static make(fill: Fill): H; take(level: Level); both(x: Both); }";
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
    fn a_literal_beside_an_enum_holding_a_string_is_its_constant() {
        let out = rust(
            "ir 1;\nenum Duration { Text(str); Number(f64); }\nenum Delay { Text(str); Number(f64); @js(\"[dynamic]\") Dynamic; }\ninterface R { get delay(): Delay; set delay(value: Duration); @js(name = \"delay\", args = (\"[dynamic]\")) set delayDynamic(); }",
            &GenerateOptions::new(),
        );
        has(&out, "pub fn set_delay(this: &R, val: &str);");
        has(&out, "pub fn set_delay_with_f64(this: &R, val: f64);");
        has(&out, "pub fn set_delay_dynamic(&self) {");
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
    fn a_held_enum_takes_the_bare_name_in_both_configurations() {
        let ir = "ir 1;\nclass Req {}\nclass Url {}\nenum Info { Req(Req); Str(str); }\nenum Input { Info(Info); Url(Url); }\nclass O { get i(): Input; set i(value: Input); }\nfetch(input: Input);";
        let mono = GenerateOptions::new().experimental_generic_mono(true);
        for options in [GenerateOptions::new(), mono] {
            let out = rust(ir, &options);
            for name in [
                "pub fn set_i(this: &O, val: &Input);",
                "pub fn set_i_with_info(this: &O, val: &Info);",
                "pub fn set_i_with_req(this: &O, val: &Req);",
                "pub fn set_i_with_url(this: &O, val: &Url);",
                "pub fn fetch(input: &Input);",
                "pub fn fetch_with_info(input: &Info);",
                "pub fn fetch_with_req(input: &Req);",
                "pub fn fetch_with_url(input: &Url);",
            ] {
                has(&out, name);
            }
            assert!(out.contains("pub fn fetch_with_str("), "{out}");
        }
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
            "ir 1;\nnamespace NS { class B {} class C {} enum BC { B(B); C(C); } f(p: BC); namespace In { g(p: BC); } }\nh(p: NS.BC);",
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
        has(
            &out,
            "scan(::core::iter::repeat(()), self.iterator(), read)",
        );
    }
}
