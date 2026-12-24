//! Unions (IR.md §8): [`decl`] is the enum a union reads as.
//!
//! An import's parameter of a payload enum `U` (IR.md §7): every value
//! arm of `U` makes the same JS call, so the import also has a variant per
//! arm, the key with that arm's type in place of `U`, which the bridge
//! derives when a language imports it.

use std::collections::HashMap;

use crate::enums::{self, Flat, Shape};
use crate::instance::{implies, Alt, Head};
use crate::ir::*;
use crate::key::{Keyed, Keys, Role};
use crate::naming;
use crate::resolve::{Context, Symbols, TypeDecl};

/// Derived variants past this many per member aren't enumerated.
pub const MAX_VARIANTS: usize = 4096;

/// The enum a parameter's type names, through its `?`s.
pub fn enum_path(t: &Type) -> Option<&Path> {
    match t {
        Type::Nullable(t, _) => enum_path(t),
        Type::Named(r) => Some(&r.path),
        _ => None,
    }
}

/// The enum a union of `arms` reads as (§8), `arms` as
/// [`Symbols::union`] reads them: the declaration the producer writes for
/// those arms, in their order and with its names, so the union has that
/// enum's indices, wire and tests. `Err` says why the arms make none.
///
/// * A string literal is a unit arm, and a `Str` that ends a union with
///   one is its `@fallback`: any other string.
/// * A number literal is a unit arm among literals alone or beside `f64`,
///   and an `F64` that ends a union with one is its `@fallback`: any
///   other number.
/// * Literals alone are each a unit arm, one literal alone included.
/// * Any other type is a payload arm.
pub fn decl(arms: &[Type]) -> Result<Enum, String> {
    if arms.len() < 2 && !matches!(arms, [Type::Lit(_)]) {
        return Err("a union has at least two arms, or is one literal".into());
    }
    let strs = arms.iter().any(|t| matches!(t, Type::Lit(Literal::Str(_))));
    let nums = arms
        .iter()
        .any(|t| matches!(t, Type::Lit(Literal::Int(_) | Literal::Float(_))));
    let literals = unit_set(arms);
    // A number literal beside its primitive, tested or the fallback.
    let number = arms
        .iter()
        .any(|t| matches!(t, Type::Scalar(Scalar::F64) | Type::ScalarBox(Scalar::F64)));
    let mut used = naming::Used::default();
    // An enum's name is an identifier, so it has an arm's word where the
    // arm is named by a number.
    let mut worded = naming::Used::default();
    let mut words: Vec<(String, bool)> = Vec::new();
    let mut out: Vec<Arm> = Vec::new();
    for (i, t) in arms.iter().enumerate() {
        let mut arm = Arm {
            meta: Meta::default(),
            name: String::new(),
            payload: Vec::new(),
            value: None,
        };
        let last = i + 1 == arms.len();
        match t {
            Type::Lit(l @ Literal::Str(_)) => arm.meta.attrs.js = vec![JsEntry::Literal(l.clone())],
            Type::Lit(l @ (Literal::Int(_) | Literal::Float(_))) if literals || number => {
                arm.meta.attrs.js = vec![JsEntry::Literal(l.clone())]
            }
            Type::Lit(l @ Literal::Bool(_)) if literals => {
                arm.meta.attrs.js = vec![JsEntry::Literal(l.clone())]
            }
            Type::Lit(_) => {
                return Err(format!(
                "`{}` is an arm only among literals alone or beside its primitive; beside another arm it's its primitive",
                crate::text::print_type(t)
            ))
            }
            Type::StrBox if strs && last => {
                arm.meta.attrs.fallback = true;
                arm.payload = vec![Type::StrBox];
            }
            Type::ScalarBox(Scalar::F64) if nums && last => {
                arm.meta.attrs.fallback = true;
                arm.payload = vec![t.clone()];
            }
            t => arm.payload = vec![t.clone()],
        }
        let (name, word) = match arm.meta.attrs.fallback {
            true => ("Other".into(), (naming::type_word(t), true)),
            false => (
                naming::arm_name(t),
                (worded.declare(&naming::arm_word(t)), false),
            ),
        };
        arm.name = used.declare(&name);
        words.push(word);
        out.push(arm);
    }
    Ok(Enum {
        meta: Meta::default(),
        name: naming::enum_name(words.iter().map(|(n, f)| (n.as_str(), *f))),
        carrier: None,
        extends: Vec::new(),
        arms: out,
        members: Vec::new(),
    })
}

/// Whether `arms`, as they read, are the arms of a unit enum (§8):
/// literals alone.
pub fn unit_set(arms: &[Type]) -> bool {
    let literal = |t: &Type| {
        matches!(
            t,
            Type::Lit(Literal::Str(_) | Literal::Int(_) | Literal::Float(_) | Literal::Bool(_))
        )
    };
    arms.iter().all(literal)
}

/// Whether a union of `arms`, as they read, is no arm of the union it's
/// written in, which lists its literals in its place (§8): string literals
/// alone.
pub(crate) fn splices(arms: &[Type]) -> bool {
    arms.iter().all(|t| matches!(t, Type::Lit(Literal::Str(_))))
}

/// `t` with the type its `?`s wrap replaced by `with`.
fn substitute(t: &Type, with: &Type) -> Type {
    match t {
        Type::Nullable(t, n) => Type::optional(substitute(t, with), *n),
        _ => with.clone(),
    }
}

/// `with` under the empties of `t`, a parameter's type: those
/// written on it, and those its aliases and a union's arms bring it.
fn under(symbols: &Symbols<'_>, t: &Type, cx: &Context<'_>, with: &Type) -> Type {
    let (_, undefined, null) = symbols.empties(t, cx);
    let with = match undefined {
        true => Type::optional(with.clone(), false),
        false => with.clone(),
    };
    match null {
        true => Type::optional(with, true),
        false => with,
    }
}

/// Calls `f` with the enum `t` reads as under its empties, flattened: the
/// declared enum it names, or the one a union's arms make ([`decl`]).
/// `None` where `t` is neither, and `Some(None)` where the enum has
/// errors of its own.
pub fn with_flat<R>(
    symbols: &Symbols<'_>,
    t: &Type,
    cx: &Context<'_>,
    f: impl FnOnce(&Flat<'_>) -> R,
) -> Option<Option<R>> {
    let (inner, ..) = symbols.empties(t, cx);
    let head = symbols.head(&inner, cx);
    if let (Type::Union(arms), ..) = symbols.empties(&head, cx) {
        let decl = decl(&arms).ok();
        let flat = decl
            .as_ref()
            .and_then(|d| enums::flatten_union(symbols, d, cx).ok());
        return Some(flat.as_ref().map(f));
    }
    let e = enums::resolve(symbols, enum_path(&head)?, cx)?;
    Some(enums::flatten(symbols, e).ok().as_ref().map(f))
}

/// The payload type of each of `flat`'s arms that has one, readable from
/// any context: a lone payload is its type, several a tuple of them.
pub fn payloads(symbols: &Symbols<'_>, flat: &Flat<'_>) -> Vec<Type> {
    flat.arms
        .iter()
        .filter(|a| !a.arm.payload.is_empty())
        .map(|a| {
            let cx = a.context();
            let q = |t: &Type| symbols.absolute(t, &cx, &HashMap::new());
            match a.arm.payload.as_slice() {
                [t] => q(t),
                ts => Type::Tuple(ts.iter().map(q).collect()),
            }
        })
        .collect()
}

/// Whether `flat` has a value arm: a payload that is no fallback's, which
/// an open set of literals has none of.
pub fn valued(flat: &Flat<'_>) -> bool {
    let value = |a: &enums::FlatArm<'_>| !a.arm.payload.is_empty() && !a.is_fallback();
    flat.shape == Shape::Payload && flat.arms.iter().any(value)
}

/// Whether an import's parameter of type `t` has a variant per arm (§7):
/// it names a payload enum under its empties, with an arm that holds a
/// value other than its fallback's, and no two arms derive the same
/// variant ([`clash`]). An open set of literals is passed as a value.
pub fn expands(keys: &Keys<'_>, t: &Type, cx: &Context<'_>) -> bool {
    with_flat(&keys.symbols, t, cx, valued).flatten() == Some(true) && clash(keys, t, cx).is_none()
}

/// The first two arms of a parameter of the enum `t` to derive the
/// same variant, as its key spells it: an alias as its type, the
/// parameter's `?` once, a `buffer` also as each class it's one of. A
/// union that is an arm is the one type it is.
pub fn clash(keys: &Keys<'_>, t: &Type, cx: &Context<'_>) -> Option<String> {
    let symbols = &keys.symbols;
    let clash = |flat: &Flat<'_>| {
        let arms = flat.arms.iter().filter(|a| !a.arm.payload.is_empty());
        let mut seen: Vec<(String, &str)> = Vec::new();
        for (a, payload) in arms.zip(payloads(symbols, flat)) {
            let derived: Vec<String> = with_handles(under(symbols, t, cx, &payload))
                .iter()
                .map(|v| keys.ty(v, cx))
                .collect();
            if let Some((spelled, other)) = seen.iter().find(|(s, _)| derived.contains(s)) {
                let this = match flat.this.loc {
                    Some(_) => flat.this.to_string(),
                    None => keys.ty(t, cx),
                };
                return Some(format!(
                    "`{this}`'s arms `{other}` and `{}` both derive `{spelled}`",
                    a.arm.name
                ));
            }
            seen.extend(derived.into_iter().map(|s| (s, &*a.arm.name)));
        }
        None
    };
    with_flat(symbols, t, cx, clash)??
}

const ARRAY: &str = "an array";
const OBJECT: &str = "an object";
const TUPLE: &str = "an array of ";

/// Each set of `flat`'s arms that run the same arm test (§8), with what
/// the test takes, as indices into [`Flat::arms`] in discrimination
/// order. The bridge can't tell them apart: reading, the first takes
/// every value of the others. Fallbacks and nested enums aren't compared.
/// A tuple's test is also its length, and a tuple tested after an array
/// is also in the array's set. A struct is tested as any object, as an
/// interface with no `instance` is. So is an interface tested as any object
/// in the set of a class it extends, whichever of the two is tested
/// first: each of its values is the class's ([`crate::instance::held`]).
/// Two `instance` tests are the same where each passes every value the
/// other's arm is for ([`crate::instance::implies`]), however each is
/// written; where one alone does it is the wider, and an order reads
/// both.
pub fn indistinct(symbols: &Symbols<'_>, flat: &Flat<'_>) -> Vec<(String, Vec<usize>)> {
    let mut sets: Vec<(Test, Vec<usize>)> = Vec::new();
    // What the values of each interface tested so far as any object pass.
    let mut held: Vec<Vec<Alt>> = Vec::new();
    for &i in &flat.discrimination {
        let Some(test) = arm_test(symbols, &flat.arms[i]) else {
            continue;
        };
        // An array's test passes a tuple of any length.
        if test.spelled.starts_with(TUPLE) {
            if let Some((_, arms)) = sets.iter_mut().find(|(t, _)| t.spelled == ARRAY) {
                arms.push(i);
            }
        }
        // An interface's values are those of a class it extends, so the
        // first test to take them all reads them, and a test that would
        // isn't reached after the interface's, which takes any object.
        let takes = |by: &Option<Vec<Alt>>, of: &Vec<Alt>| {
            by.as_ref().is_some_and(|by| implies(symbols, of, by))
        };
        if let (None, Some(of)) = (&test.alts, &test.held) {
            let reads = |(t, _): &&mut (Test, Vec<usize>)| takes(&t.alts, of);
            if let Some((_, arms)) = sets.iter_mut().find(reads) {
                arms.push(i);
            }
            held.push(of.clone());
        }
        if held.iter().any(|of| takes(&test.alts, of)) {
            if let Some((_, arms)) = sets.iter_mut().find(|(t, _)| t.spelled == OBJECT) {
                arms.push(i);
            }
        }
        let same = |(t, _): &&mut (Test, Vec<usize>)| match (&t.alts, &test.alts) {
            (Some(_), Some(_)) => takes(&t.alts, &test.of()) && takes(&test.alts, &t.of()),
            _ => t.spelled == test.spelled,
        };
        match sets.iter_mut().find(same) {
            Some((_, arms)) => arms.push(i),
            None => sets.push((test, vec![i])),
        }
    }
    sets.retain(|(_, arms)| arms.len() > 1);
    sets.into_iter()
        .map(|(t, arms)| (t.spelled, arms))
        .collect()
}

/// Each alternative of an arm's `instance` test that an arm tested ahead
/// of it takes every value of (§8): the arm, that earlier arm, as indices
/// into [`Flat::arms`], and the alternative. A value it describes is never
/// read as the arm it's for, where one of the arm's other alternatives
/// is: `[role = "user"] | [role = "assistant"]` after `[role = "user"]`.
/// An interface's values are those of each class and interface it
/// extends ([`crate::instance::held`]), whether its test names them or
/// not: `[kind = "far"]` after a class its interface extends.
/// Not arms of one test, which [`indistinct`] gives, nor a test that
/// doesn't itself describe what the earlier takes: an interface with no
/// `instance` after one told from it, `[x]` after `[x, y]`.
pub fn shadowed(symbols: &Symbols<'_>, flat: &Flat<'_>) -> Vec<(usize, usize, Alt)> {
    let same = indistinct(symbols, flat);
    let mut ahead: Vec<(usize, Vec<Alt>)> = Vec::new();
    let mut out = Vec::new();
    for &i in &flat.discrimination {
        let Some(test) = arm_test(symbols, &flat.arms[i]) else {
            continue;
        };
        let Some(alts) = test.alts.clone() else {
            continue;
        };
        let of = test.of();
        for alt in &alts {
            // What a value that passes this alternative does: an
            // interface's are those of what it extends too, which its
            // own test needn't name.
            let this = std::slice::from_ref(alt);
            let narrows = |h: &&Alt| implies(symbols, std::slice::from_ref(*h), this);
            let mut held: Vec<Alt> = of.iter().filter(narrows).cloned().collect();
            if held.is_empty() {
                held.push(alt.clone());
            }
            let takes = |(by, test): &&(usize, Vec<Alt>)| {
                let one = same
                    .iter()
                    .any(|(_, set)| set.contains(by) && set.contains(&i));
                !one && implies(symbols, &held, test)
            };
            if let Some((by, _)) = ahead.iter().find(takes) {
                out.push((i, *by, alt.clone()));
            }
        }
        ahead.push((i, alts));
    }
    out
}

/// The test the arm `a` runs, its own `instance` or its payload's: `None`
/// for an arm with no payload, a fallback and a nested enum.
fn arm_test(symbols: &Symbols<'_>, a: &crate::enums::FlatArm<'_>) -> Option<Test> {
    if a.arm.payload.is_empty() || a.is_fallback() {
        return None;
    }
    let acx = a.context();
    let own = a
        .arm
        .meta
        .attrs
        .js
        .instance()
        .and_then(|preds| crate::instance::alts(symbols, preds, &acx));
    match (own, a.arm.payload.as_slice()) {
        (Some(alts), payload) => {
            let held = crate::instance::held_in(symbols, &alts, payload, &acx);
            Some(Test::instance(alts, Some(held)))
        }
        (None, [t]) => test(symbols, t, &acx),
        (None, ts) => Some(Test::spelled(format!("{TUPLE}{}", ts.len()))),
    }
}

/// The test one arm runs, for telling two apart.
struct Test {
    /// The test as a warning names it, equal where two tests are.
    spelled: String,
    /// The alternatives of a class's or an `instance`'s.
    alts: Option<Vec<Alt>>,
    /// What each value of the arm passes beyond its test
    /// ([`crate::instance::held`]): an interface's are those of each
    /// class and interface it extends.
    held: Option<Vec<Alt>>,
}

impl Test {
    fn spelled(spelled: impl Into<String>) -> Test {
        Test {
            spelled: spelled.into(),
            alts: None,
            held: None,
        }
    }

    fn instance(alts: Vec<Alt>, held: Option<Vec<Alt>>) -> Test {
        Test {
            spelled: format!("`{}`", crate::instance::spell(&alts)),
            alts: Some(alts),
            held,
        }
    }

    /// What each value of the arm passes: at the least, its test.
    fn of(&self) -> Vec<Alt> {
        let of = self.held.as_ref().or(self.alts.as_ref());
        of.cloned().unwrap_or_default()
    }
}

/// The kind of value an arm of type `t` tests for (§8), where a
/// property's kind in an `instance` test names one (§4): a string, a
/// number, a boolean, a bigint, an array or a tuple, or an instance of a
/// class that has no `instance` of its own. `None` for any other test.
pub fn kind(symbols: &Symbols<'_>, t: &Type, cx: &Context<'_>) -> Option<PropKind<Head>> {
    let scalar = |s: Scalar| match s {
        Scalar::Bool => PropKind::Bool,
        Scalar::I64 | Scalar::U64 => PropKind::BigInt,
        _ => PropKind::Number,
    };
    Some(match symbols.head(t, cx) {
        Type::Str | Type::StrBox => PropKind::Str,
        Type::Scalar(s) | Type::ScalarBox(s) => scalar(s),
        Type::BigInt | Type::BigIntBox => PropKind::BigInt,
        Type::Tuple(_) | Type::TupleBox(_) | Type::Array(_) | Type::ArrBox(_) => PropKind::Array,
        Type::Named(r) => match symbols.resolve_decl(&r.path, cx)? {
            // A carrier enum is its carrier's number.
            (_, TypeDecl::Enum(_)) => scalar(crate::enums::carrier(symbols, &r.path, cx)?),
            (loc, TypeDecl::Class(c)) => {
                if c.kind != ClassKind::Class || c.meta.attrs.js.instance().is_some() {
                    return None;
                }
                PropKind::Class(Head::Class(loc, symbols.lib_of(&r.path, cx)))
            }
            _ => return None,
        },
        _ => return None,
    })
}

/// The arm test a payload of type `t` runs (§8), where two equal tests
/// can't tell their arms apart; `None` for a nested enum, which is
/// discriminated by its own arms.
fn test(symbols: &Symbols<'_>, t: &Type, cx: &Context<'_>) -> Option<Test> {
    let head = symbols.head(t, cx);
    let of_kind = match kind(symbols, &head, cx) {
        Some(PropKind::Str) => Some("`string`"),
        Some(PropKind::Number) => Some("`number`"),
        Some(PropKind::Bool) => Some("`boolean`"),
        Some(PropKind::BigInt) => Some("`bigint`"),
        Some(PropKind::Array) => Some(ARRAY),
        Some(PropKind::Class(_)) | None => None,
    };
    Some(Test::spelled(match head {
        // A tuple's test is also its length.
        Type::Tuple(ts) | Type::TupleBox(ts) => format!("{TUPLE}{}", ts.len()),
        _ if of_kind.is_some() => of_kind?.into(),
        Type::Fn(_) => "a function".into(),
        Type::Future(..) => "a thenable".into(),
        Type::Vec(e) | Type::VecBox(e) => format!("a `{e:?}[]`"),
        Type::Buffer => "a buffer".into(),
        Type::Any | Type::Nullable(..) => "anything".into(),
        Type::Named(r) => match symbols.resolve_decl(&r.path, cx) {
            Some((_, TypeDecl::Class(_))) => {
                let held = crate::instance::held(symbols, &r.path, cx);
                return Some(match crate::instance::of_arm(symbols, &r.path, cx) {
                    Some(alts) => Test::instance(alts, held),
                    None => Test {
                        held,
                        ..Test::spelled(OBJECT)
                    },
                });
            }
            // A struct is any object of its fields (§4), which no test
            // tells from another plain object.
            Some((_, TypeDecl::Struct(_))) => OBJECT.into(),
            // An enum with no carrier is discriminated by its own arms.
            _ => return None,
        },
        _ => return None,
    }))
}

/// The classes a `buffer` is one of (IR.md §3).
pub const BUFFER_HANDLES: [&str; 2] = ["ArrayBuffer", "ArrayBufferView"];

pub(crate) fn is_buffer(t: &Type) -> bool {
    match t {
        Type::Nullable(t, _) => is_buffer(t),
        t => *t == Type::Buffer,
    }
}

/// Whether `k` has [`variants`]: an import with a parameter of a payload
/// enum ([`expands`]) or a `buffer`.
pub fn varies(keys: &Keys<'_>, k: &Keyed<'_>) -> bool {
    let import = matches!(k.role, Role::Import(_));
    let varies = |p: &Param| is_buffer(&p.ty) || import && expands(keys, &p.ty, &k.cx);
    k.member.params.iter().any(varies)
}

/// `t` and, where it's a `buffer`, each class it also takes as the
/// object itself.
fn with_handles(t: Type) -> Vec<Type> {
    let handles: Vec<Type> = match is_buffer(&t) {
        true => BUFFER_HANDLES
            .iter()
            .map(|n| {
                let class = Type::Named(TypeRef {
                    path: Path::rooted([*n]),
                    args: Vec::new(),
                });
                substitute(&t, &class)
            })
            .collect(),
        false => Vec::new(),
    };
    std::iter::once(t).chain(handles).collect()
}

/// Each specialized variant of `k`'s parameters, as its key and parameter
/// types. A parameter of a payload enum `U` takes `U` or one value arm's type and a
/// `buffer` its bytes or one of its classes, independently, and at least
/// one parameter takes other than its own type.
pub fn variants(keys: &Keys<'_>, k: &Keyed<'_>) -> Vec<(String, Vec<Type>)> {
    let m = k.member;
    if !varies(keys, k) {
        return Vec::new();
    }
    let import = matches!(k.role, Role::Import(_));
    let tail = keys.params(m, m.params.iter().map(|p| &p.ty), &k.cx);
    let Some(prefix) = k.key.strip_suffix(&tail) else {
        return Vec::new();
    };
    let mut choices: Vec<Vec<Type>> = Vec::new();
    for p in &m.params {
        let mut c = with_handles(p.ty.clone());
        if import && expands(keys, &p.ty, &k.cx) {
            let symbols = &keys.symbols;
            let arms = with_flat(symbols, &p.ty, &k.cx, |flat| payloads(symbols, flat));
            for a in arms.flatten().into_iter().flatten() {
                c.extend(with_handles(under(symbols, &p.ty, &k.cx, &a)));
            }
        }
        choices.push(c);
    }
    let total: usize = choices.iter().map(Vec::len).product();
    if total > MAX_VARIANTS {
        return Vec::new();
    }
    let mut out = Vec::new();
    for n in 1..total {
        let mut at = n;
        let mut tys = Vec::with_capacity(choices.len());
        for c in &choices {
            tys.push(c[at % c.len()].clone());
            at /= c.len();
        }
        out.push((format!("{prefix}{}", keys.params(m, &tys, &k.cx)), tys));
    }
    out
}

/// Whether `a` and `b` make the same JS call: the same kind, name,
/// arguments ([`Member::args`]) and other `@js`, with parameters matched by
/// position.
pub fn same_call(a: &Member, b: &Member) -> bool {
    let norm = |m: &Member| {
        let names: Vec<&str> = m.params.iter().map(|p| p.name.as_str()).collect();
        let at = |n: &str| match names.iter().position(|x| *x == n) {
            Some(i) => format!("${i}"),
            None => n.to_string(),
        };
        let js: Vec<JsEntry> = m
            .meta
            .attrs
            .js
            .iter()
            .filter(|j| !matches!(j, JsEntry::Args(_)))
            .map(|j| match j {
                JsEntry::Object(e) => JsEntry::Object(expr(e, &at)),
                JsEntry::Super(t) => JsEntry::Super(exprs(t, &at)),
                JsEntry::Let(x, e) => JsEntry::Let(x.clone(), expr(e, &at)),
                JsEntry::Cancel(e) => JsEntry::Cancel(expr(e, &at)),
                j => j.clone(),
            })
            .collect();
        (m.kind.clone(), m.is_static, js, exprs(&m.args(), &at))
    };
    norm(a) == norm(b)
}

fn exprs(es: &[Expr], at: &dyn Fn(&str) -> String) -> Vec<Expr> {
    es.iter().map(|x| expr(x, at)).collect()
}

fn expr(e: &Expr, at: &dyn Fn(&str) -> String) -> Expr {
    match e {
        Expr::Ref { path, call } => Expr::Ref {
            path: match path.as_slice() {
                [p, rest @ ..] => std::iter::once(at(p)).chain(rest.iter().cloned()).collect(),
                [] => Vec::new(),
            },
            call: call.as_ref().map(|c| exprs(c, at)),
        },
        Expr::Array(elems) => Expr::Array(exprs(elems, at)),
        Expr::Fill { over, fields } => Expr::Fill {
            over: over.as_deref().map(at),
            fields: fields
                .iter()
                .map(|(f, x)| (f.clone(), expr(x, at)))
                .collect(),
        },
        Expr::Spread(p) => Expr::Spread(at(p)),
        e => e.clone(),
    }
}
