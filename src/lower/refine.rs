//! An arm's test is its payload's own (IR.md §8), and two interfaces'
//! tests may take the same values: one told by `role: "user"` takes each
//! message of that role of one told by `role: "user" | "assistant"`, and is
//! listed first, being the narrower. Where the first requires a property
//! to be of one kind of value, a string or an array, and the second
//! doesn't, the first's arm asks that too, in an `instance` of its own:
//! the values the second alone describes are then read as the second.
//!
//! The test is the enum's, written on its arm, and never the
//! interface's: what an interface is tested by doesn't follow from the
//! unions that name it.

use std::collections::HashSet;

use ts_gen_abi::enums::{self, EnumRef, Flat};
use ts_gen_abi::instance::{self, Alt, Head};
use ts_gen_abi::ir::{self as abi, Holds, JsEntries, PropKind};
use ts_gen_abi::key::Keys;
use ts_gen_abi::resolve::{Context, Location, Symbols, Target, TypeDecl};
use ts_gen_abi::union;

/// What a property of one type may hold.
#[derive(Default)]
struct May {
    /// Each value, as the kinds a check of it takes: two for an `i64`,
    /// a bigint or a number, the class of an object, and none for one
    /// no kind names: a function, a buffer, a promise.
    values: Vec<Vec<PropKind<Head>>>,
    /// `null` or `undefined`.
    empty: bool,
    /// Any value: `Any`, which a type that isn't evaluated reads as too.
    any: bool,
    /// A type parameter's, which each use decides.
    open: bool,
}

/// A value of the one kind a check of it takes, where a kind names it.
fn value(kind: Option<PropKind<Head>>) -> Vec<PropKind<Head>> {
    kind.into_iter().collect()
}

impl May {
    fn of(symbols: &Symbols<'_>, t: &abi::Type, cx: &Context<'_>) -> May {
        let mut may = May::default();
        may.add(symbols, t, cx, 0);
        may
    }

    fn add(&mut self, symbols: &Symbols<'_>, t: &abi::Type, cx: &Context<'_>, depth: usize) {
        use abi::Scalar::{I64, U64};
        use abi::Type as T;
        let (bare, undefined, null) = symbols.empties(t, cx);
        self.empty |= undefined || null;
        if depth > 16 {
            self.any = true;
            return;
        }
        match symbols.head(&bare, cx) {
            T::Any | T::Index(..) | T::Nullable(..) => self.any = true,
            T::Lit(abi::Literal::Null) => self.empty = true,
            T::Lit(l) => self.values.push(value(PropKind::of_literal(&l))),
            T::Union(arms) => arms
                .iter()
                .for_each(|a| self.add(symbols, a, cx, depth + 1)),
            // A value of one is checked as a bigint or a number, though
            // its arm takes the bigint alone (IR.md §8).
            T::Scalar(I64 | U64) | T::ScalarBox(I64 | U64) => {
                self.values.push(vec![PropKind::BigInt, PropKind::Number]);
            }
            T::Named(r) => match symbols.resolve(&r.path, cx) {
                Some(Target::TypeParam | Target::Assoc) => self.open = true,
                Some(Target::Decl(_, TypeDecl::Enum(_))) => {
                    match enums::carrier(symbols, &r.path, cx) {
                        // A carrier enum's value is its carrier's.
                        Some(carrier) => self.add(symbols, &T::Scalar(carrier), cx, depth + 1),
                        None => self.arms(symbols, &r.path, cx, depth),
                    }
                }
                // An object, of the class or interface it names or of
                // one the IR doesn't declare.
                _ => {
                    let class = instance::class(symbols, &r.path, cx);
                    self.values.push(vec![PropKind::Class(class)]);
                }
            },
            _ => self.values.push(value(union::kind(symbols, &bare, cx))),
        }
    }

    /// An enum's value is one of its arms'.
    fn arms(&mut self, symbols: &Symbols<'_>, path: &abi::Path, cx: &Context<'_>, depth: usize) {
        let flat = enums::resolve(symbols, path, cx).and_then(|e| enums::flatten(symbols, e).ok());
        let Some(flat) = flat else {
            self.any = true;
            return;
        };
        for a in &flat.arms {
            match a.arm.payload.as_slice() {
                // A unit `@fallback` takes any value no arm does.
                [] => match a.arm.meta.attrs.js.literal() {
                    Some(l) => self.values.push(value(PropKind::of_literal(l))),
                    None => self.any = true,
                },
                [t] => self.add(symbols, t, &a.context(), depth + 1),
                // Several fields are a tuple.
                _ => self.values.push(vec![PropKind::Array]),
            }
        }
    }

    /// The one kind every value is of, where a test can ask for it by a
    /// word: a class may have no value at runtime to test by (IR.md §8),
    /// so a property of one is of no such kind.
    fn one(&self) -> Option<PropKind<Head>> {
        if self.empty || self.any || self.open {
            return None;
        }
        let [first] = self.values.first()?.as_slice() else {
            return None;
        };
        let same = |v: &Vec<PropKind<Head>>| v.as_slice() == std::slice::from_ref(first);
        (first.word().is_some() && self.values.iter().all(same)).then(|| first.clone())
    }

    /// Whether every value may be of `kind`, for all the type says: a
    /// type parameter may be given that kind, a value checked as one of
    /// two kinds may be of either, and an object may be an array, as a
    /// test takes the two ([`instance::excludes`]).
    fn only(&self, symbols: &Symbols<'_>, kind: &PropKind<Head>) -> bool {
        let kind = Holds::Kind(kind.clone());
        let may = |v: &Vec<PropKind<Head>>| {
            v.iter()
                .any(|k| !instance::excludes(symbols, &Holds::Kind(k.clone()), &kind))
        };
        self.open
            || !self.empty && !self.any && !self.values.is_empty() && self.values.iter().all(may)
    }
}

/// Calls `f` with each property a value of the class or interface `path`
/// names in `cx` has, by its JS name and as what reads it declares it, a
/// getter or a `@js(getter)` method: its own in the order declared, then
/// those of each class and interface it extends, a name once, as the
/// nearest declares it.
fn props(
    symbols: &Symbols<'_>,
    path: &abi::Path,
    cx: &Context<'_>,
    seen: &mut HashSet<(Option<usize>, Location)>,
    names: &mut Vec<String>,
    f: &mut dyn FnMut(&str, &abi::Type, &Context<'_>),
) {
    let (Some((loc, TypeDecl::Class(c))), Some(inside)) =
        (symbols.resolve_decl(path, cx), symbols.inside(path, cx))
    else {
        return;
    };
    if !seen.insert((symbols.lib_of(path, cx), loc)) {
        return;
    }
    let inside = inside.with_class(c);
    for m in &c.members {
        let js = &m.meta.attrs.js;
        let name = match &m.kind {
            abi::MemberKind::Get(name) => name,
            // An accessor that is no field reads it by a method
            // (IR.md §6).
            abi::MemberKind::Method(name) if js.contains(&abi::JsEntry::Getter) => name,
            _ => continue,
        };
        let name = m.meta.attrs.js.rename().unwrap_or(name);
        let keyed = m
            .meta
            .attrs
            .js
            .iter()
            .any(|j| matches!(j, abi::JsEntry::Symbol(_)));
        if m.is_static || keyed || names.iter().any(|n| n == name) {
            continue;
        }
        names.push(name.to_string());
        f(name, &m.result, &inside);
    }
    for parent in &c.extends {
        props(symbols, &parent.path, &inside, seen, names, f);
    }
}

/// The class or interface the arm `a` holds, as a path of where the arm
/// is written.
fn payload<'f>(
    symbols: &Symbols<'_>,
    a: &'f enums::FlatArm<'_>,
) -> Option<(abi::Path, Context<'f>)> {
    let cx = a.context();
    let [t] = a.arm.payload.as_slice() else {
        return None;
    };
    let class = |path: &abi::Path| {
        matches!(
            symbols.resolve_decl(path, &cx),
            Some((_, TypeDecl::Class(_)))
        )
    };
    let path = match (t, symbols.head(t, &cx)) {
        (abi::Type::Named(r), _) if class(&r.path) => r.path.clone(),
        // Through an alias, which names it from where the alias is.
        (_, abi::Type::Named(r)) if class(&r.path) => symbols.absolute_path(&r.path, &cx),
        _ => return None,
    };
    // A lib's declaration the IR declares over has no path of its own.
    (!matches!(path.base, abi::Base::Lib(..))).then_some((path, cx))
}

/// The property that tells the arm `first` from the alternative `alt`
/// of the later arm `later`, which its test takes whole: the first, as
/// `first` declares them, that it requires to be of one kind and
/// `later` doesn't hold to that kind, where `alt` doesn't ask for it
/// already.
fn telling(
    symbols: &Symbols<'_>,
    first: &enums::FlatArm<'_>,
    later: &enums::FlatArm<'_>,
    alt: &Alt,
) -> Option<(String, PropKind<Head>)> {
    let (first, fcx) = payload(symbols, first)?;
    let (later, lcx) = payload(symbols, later)?;
    let mut theirs: Vec<(String, May)> = Vec::new();
    let seen = &mut HashSet::new();
    props(
        symbols,
        &later,
        &lcx,
        seen,
        &mut Vec::new(),
        &mut |name, t, cx| theirs.push((name.to_string(), May::of(symbols, t, cx))),
    );
    let mut found = None;
    let seen = &mut HashSet::new();
    props(
        symbols,
        &first,
        &fcx,
        seen,
        &mut Vec::new(),
        &mut |name, t, cx| {
            if found.is_some() || !ts_gen_abi::text::is_ident(name) {
                return;
            }
            let Some(kind) = May::of(symbols, t, cx).one() else {
                return;
            };
            let confined = theirs
                .iter()
                .any(|(theirs, may)| theirs == name && may.only(symbols, &kind));
            let asked = Alt {
                head: None,
                props: vec![(name.to_string(), Holds::Kind(kind.clone()))],
            };
            let asks = instance::implies(symbols, std::slice::from_ref(alt), &[asked]);
            if !confined && !asks {
                found = Some((name.to_string(), kind));
            }
        },
    );
    found
}

/// `flat` with the arm at each index of `tests` tested by its `instance`
/// there, for `f`.
fn with_tests<R>(
    flat: &Flat<'_>,
    tests: &[(usize, abi::InstancePred)],
    f: impl FnOnce(&Flat<'_>) -> R,
) -> R {
    let arms: Vec<abi::Arm> = tests
        .iter()
        .map(|(i, pred)| {
            let mut arm = flat.arms[*i].arm.clone();
            arm.meta
                .attrs
                .js
                .push(abi::JsEntry::Instance(vec![pred.clone()]));
            arm
        })
        .collect();
    let mut told: Flat<'_> = flat.clone();
    for ((i, _), arm) in tests.iter().zip(&arms) {
        told.arms[*i].arm = arm;
    }
    f(&told)
}

/// The test of each arm of `flat` that is told from a later arm by the
/// kind of a property, as indices into [`Flat::arms`], `flat` in the
/// order its arms are tested in.
///
/// An arm's test takes whole an alternative of a later arm's
/// ([`union::shadowed`]). Its own is then its payload's with a property
/// of a kind for each such alternative ([`telling`]), in the order the
/// payload declares them. It is told from every alternative it takes or
/// from none: an alternative left to it would no longer be seen to be,
/// as the test that asks for more doesn't take it whole. Nor is an arm
/// told that shares its test with another ([`union::indistinct`]), which
/// asking for more would hide the same way.
///
/// Only an arm the enum declares itself, holding a class or an interface
/// under no test of the arm's own, is given one: a base's arm is the
/// base's to test, and a nested enum's is tested by that enum's arms.
pub(super) fn tests(symbols: &Symbols<'_>, flat: &Flat<'_>) -> Vec<(usize, abi::InstancePred)> {
    let mut tests: Vec<(usize, abi::InstancePred)> = Vec::new();
    let mut tried: HashSet<usize> = HashSet::new();
    loop {
        // An arm told from what it took leaves those values to the next
        // arm that takes them, which is told from them in its turn.
        let next = with_tests(flat, &tests, |told| {
            let shadowed = union::shadowed(symbols, told);
            let takes = |i: &usize| shadowed.iter().any(|(_, by, _)| by == i);
            let i = told
                .discrimination
                .iter()
                .copied()
                .find(|i| !tried.contains(i) && takes(i))?;
            Some((i, one(symbols, told, i, &shadowed)))
        });
        let Some((i, pred)) = next else {
            return tests;
        };
        tried.insert(i);
        tests.extend(pred.map(|pred| (i, pred)));
    }
}

/// The test of the arm `i` of `flat`, told from each alternative of
/// `shadowed` it takes.
fn one(
    symbols: &Symbols<'_>,
    flat: &Flat<'_>,
    i: usize,
    shadowed: &[(usize, usize, Alt)],
) -> Option<abi::InstancePred> {
    let arm = &flat.arms[i];
    let own = std::ptr::eq(arm.owner.decl, flat.this.decl);
    if !own || arm.is_fallback() || arm.arm.meta.attrs.js.instance().is_some() {
        return None;
    }
    let shared = union::indistinct(symbols, flat);
    if shared.iter().any(|(_, set)| set.contains(&i)) {
        return None;
    }
    let (path, cx) = payload(symbols, arm)?;
    let mut asked: Vec<(String, PropKind<Head>)> = Vec::new();
    for (later, _, alt) in shadowed.iter().filter(|(_, by, _)| *by == i) {
        let prop = telling(symbols, arm, &flat.arms[*later], alt)?;
        if !asked.contains(&prop) {
            asked.push(prop);
        }
    }
    // In the order the arm's payload declares them.
    let mut names = Vec::new();
    let declared = &mut |name: &str, _: &abi::Type, _: &Context<'_>| names.push(name.to_string());
    props(
        symbols,
        &path,
        &cx,
        &mut HashSet::new(),
        &mut Vec::new(),
        declared,
    );
    asked.sort_by_key(|(name, _)| names.iter().position(|n| n == name));
    let props = asked
        .into_iter()
        .map(|(name, kind)| Some((name, Holds::Kind(word(kind)?))))
        .collect::<Option<Vec<_>>>()?;
    Some(abi::InstancePred {
        of: Some(path),
        props,
    })
}

/// A kind as a test writes it. One of a class isn't asked for
/// ([`May::one`]).
fn word(kind: PropKind<Head>) -> Option<PropKind> {
    PropKind::of_word(kind.word()?)
}

/// Gives each arm of the IR's enums that is told from a later one by
/// the kind of a property its test ([`tests`]), once [`super::order`]
/// has listed the arms.
pub(super) fn arms(ir: &mut abi::Ir, libs: &[abi::Ir]) {
    let mut told: Vec<(Location, String, abi::InstancePred)> = Vec::new();
    {
        let libs: Vec<&abi::Ir> = libs.iter().collect();
        let keys = Keys::with_libs(ir, &libs);
        let symbols = &keys.symbols;
        let mut all = Vec::new();
        super::order::collect(&ir.items, None, &mut Vec::new(), &mut all);
        for (loc, e) in all {
            if e.carrier.is_some() {
                continue;
            }
            let this = EnumRef {
                loc: Some(loc.clone()),
                lib: None,
                decl: e,
            };
            let Ok(flat) = enums::flatten(symbols, this) else {
                continue;
            };
            for (i, pred) in tests(symbols, &flat) {
                told.push((loc.clone(), flat.arms[i].arm.name.clone(), pred));
            }
        }
    }
    if told.is_empty() {
        return;
    }
    super::order::enums(&mut ir.items, None, &mut Vec::new(), &mut |loc, e| {
        for (_, name, pred) in told.iter().filter(|(at, ..)| at == loc) {
            if let Some(arm) = e.arms.iter_mut().find(|a| a.name == *name) {
                let test = abi::JsEntry::Instance(vec![pred.clone()]);
                arm.meta.attrs.js.push(test);
            }
        }
    });
}
