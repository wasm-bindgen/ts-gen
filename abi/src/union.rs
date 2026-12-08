//! `x: union E` parameters (IR.md §7): every arm of the payload enum `E`
//! makes the same JS call, so an import also has a variant per arm, the
//! key with that arm's payload type in place of `E`, which the bridge
//! derives when a language imports it.

use std::collections::HashMap;

use crate::enums::{self, Flat, Shape};
use crate::ir::*;
use crate::key::{Keyed, Keys};
use crate::resolve::{Context, Symbols, TypeDecl};

/// Derived variants past this many per member aren't enumerated.
pub const MAX_VARIANTS: usize = 4096;

/// The enum a `union` parameter's type names, through its `?`s.
pub fn enum_path(t: &Type) -> Option<&Path> {
    match t {
        Type::Nullable(t, _) => enum_path(t),
        Type::Named(r) => Some(&r.path),
        _ => None,
    }
}

/// `t` with the type its `?`s wrap replaced by `with`.
pub fn substitute(t: &Type, with: &Type) -> Type {
    match t {
        Type::Nullable(t, n) => Type::optional(substitute(t, with), *n),
        _ => with.clone(),
    }
}

/// The payload type of each of `flat`'s arms that has one, readable from
/// any context: a lone payload is its type, several a tuple of them.
pub fn payloads(symbols: &Symbols<'_>, flat: &Flat<'_>) -> Vec<Type> {
    flat.arms
        .iter()
        .filter(|a| !a.arm.payload.is_empty())
        .map(|a| {
            let cx = a.owner.context();
            let q = |t: &Type| symbols.absolute(t, &cx, &HashMap::new());
            match a.arm.payload.as_slice() {
                [t] => q(t),
                ts => Type::Tuple(ts.iter().map(q).collect()),
            }
        })
        .collect()
}

/// Why `E`, a `union` parameter's enum, can't be one: not a payload enum.
pub fn invalid(symbols: &Symbols<'_>, t: &Type, cx: &Context<'_>) -> Option<String> {
    let Some(path) = enum_path(t) else {
        return Some("`union` takes a payload enum".into());
    };
    let Some(e) = enums::resolve(symbols, path, cx) else {
        return Some("`union` takes a payload enum".into());
    };
    let Ok(flat) = enums::flatten(symbols, e) else {
        return None;
    };
    (flat.shape != Shape::Payload).then(|| {
        format!(
            "`{}` has no payload arm; a literal-only enum is passed as a value",
            flat.this
        )
    })
}

/// The first two arms of a `union` parameter of type `t` to derive the
/// same variant, as its key spells it: an alias as its type, the
/// parameter's `?` once, a `buffer` also as each class it's one of.
pub fn clash(keys: &Keys<'_>, t: &Type, cx: &Context<'_>) -> Option<String> {
    let e = enums::resolve(&keys.symbols, enum_path(t)?, cx)?;
    let flat = enums::flatten(&keys.symbols, e).ok()?;
    let arms = flat.arms.iter().filter(|a| !a.arm.payload.is_empty());
    let mut seen: Vec<(String, &str)> = Vec::new();
    for (a, payload) in arms.zip(payloads(&keys.symbols, &flat)) {
        let derived: Vec<String> = with_handles(substitute(t, &payload))
            .iter()
            .map(|v| keys.ty(v, cx))
            .collect();
        if let Some((spelled, other)) = seen.iter().find(|(s, _)| derived.contains(s)) {
            return Some(format!(
                "`{}`'s arms `{other}` and `{}` both derive `{spelled}`",
                flat.this, a.arm.name
            ));
        }
        seen.extend(derived.into_iter().map(|s| (s, &*a.arm.name)));
    }
    None
}

const ARRAY: &str = "an array";
const TUPLE: &str = "an array of ";

/// Each set of `flat`'s arms that run the same arm test (§8), with what
/// the test takes, as indices into [`Flat::arms`] in discrimination
/// order. The bridge can't tell them apart: reading, the first takes
/// every value of the others. Fallbacks and nested enums aren't compared.
/// A tuple's test is also its length, and a tuple tested after an array
/// is also in the array's set.
pub fn indistinct(symbols: &Symbols<'_>, flat: &Flat<'_>) -> Vec<(String, Vec<usize>)> {
    let mut sets: Vec<(String, Vec<usize>)> = Vec::new();
    for &i in &flat.discrimination {
        let a = &flat.arms[i];
        if a.arm.payload.is_empty() || a.is_fallback() {
            continue;
        }
        let acx = a.owner.context();
        let own = a
            .arm
            .meta
            .attrs
            .js
            .instance()
            .and_then(|preds| crate::instance::alts(symbols, preds, &acx));
        let test = match (own, a.arm.payload.as_slice()) {
            (Some(alts), _) => Some(format!("`{}`", crate::instance::spell(&alts))),
            (None, [t]) => test(symbols, t, &acx),
            (None, ts) => Some(format!("{TUPLE}{}", ts.len())),
        };
        let Some(test) = test else { continue };
        // An array's test passes a tuple of any length.
        if test.starts_with(TUPLE) {
            if let Some((_, arms)) = sets.iter_mut().find(|(t, _)| t == ARRAY) {
                arms.push(i);
            }
        }
        match sets.iter_mut().find(|(t, _)| *t == test) {
            Some((_, arms)) => arms.push(i),
            None => sets.push((test, vec![i])),
        }
    }
    sets.retain(|(_, arms)| arms.len() > 1);
    sets
}

/// The arm test a payload of type `t` runs (§8), where two equal tests
/// can't tell their arms apart; `None` for a nested enum, which is
/// discriminated by its own arms.
fn test(symbols: &Symbols<'_>, t: &Type, cx: &Context<'_>) -> Option<String> {
    Some(match symbols.head(t, cx) {
        Type::Str | Type::StrBox => "`string`".into(),
        Type::Scalar(Scalar::Bool) | Type::ScalarBox(Scalar::Bool) => "`boolean`".into(),
        Type::Scalar(Scalar::I64 | Scalar::U64)
        | Type::ScalarBox(Scalar::I64 | Scalar::U64)
        | Type::BigInt
        | Type::BigIntBox => "`bigint`".into(),
        Type::Scalar(_) | Type::ScalarBox(_) => "`number`".into(),
        Type::Tuple(ts) | Type::TupleBox(ts) => format!("{TUPLE}{}", ts.len()),
        Type::Array(_) | Type::ArrBox(_) => ARRAY.into(),
        Type::Fn(_) => "a function".into(),
        Type::Future(..) => "a thenable".into(),
        Type::Vec(e) | Type::VecBox(e) => format!("a `{e:?}[]`"),
        Type::Buffer => "a buffer".into(),
        Type::Any | Type::Nullable(..) => "anything".into(),
        Type::Named(r) => match symbols.resolve_decl(&r.path, cx) {
            Some((_, TypeDecl::Enum(_))) => return None,
            Some((_, TypeDecl::Class(c))) if c.meta.attrs.js.instance().is_some() => {
                let alts = crate::instance::of_type(symbols, &r.path, cx)?;
                format!("`{}`", crate::instance::spell(&alts))
            }
            Some((_, TypeDecl::Class(c))) if c.kind == ClassKind::Interface => "an object".into(),
            Some((loc, TypeDecl::Class(_))) => format!("`{}`", crate::key::location(&loc)),
            _ => return None,
        },
        _ => return None,
    })
}

/// The classes a `buffer` is one of (IR.md §3).
pub const BUFFER_HANDLES: [&str; 2] = ["ArrayBuffer", "ArrayBufferView"];

pub(crate) fn is_buffer(t: &Type) -> bool {
    match t {
        Type::Nullable(t, _) => is_buffer(t),
        t => *t == Type::Buffer,
    }
}

/// Whether `m` has [`variants`]: a `union` or `buffer` parameter.
pub fn varies(m: &Member) -> bool {
    m.params.iter().any(|p| p.union || is_buffer(&p.ty))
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
/// types. A `union` parameter takes `E` or one arm's payload and a
/// `buffer` its bytes or one of its classes, independently, and at least
/// one parameter takes other than its own type.
pub fn variants(keys: &Keys<'_>, k: &Keyed<'_>) -> Vec<(String, Vec<Type>)> {
    let m = k.member;
    if !varies(m) {
        return Vec::new();
    }
    let own: Vec<String> = m.params.iter().map(|p| keys.ty(&p.ty, &k.cx)).collect();
    let tail = format!("({})", own.join(","));
    let Some(prefix) = k.key.strip_suffix(&tail) else {
        return Vec::new();
    };
    let mut choices: Vec<Vec<Type>> = Vec::new();
    for p in &m.params {
        let mut c = with_handles(p.ty.clone());
        if p.union {
            if let Some(e) =
                enum_path(&p.ty).and_then(|path| enums::resolve(&keys.symbols, path, &k.cx))
            {
                if let Ok(flat) = enums::flatten(&keys.symbols, e) {
                    c.extend(
                        payloads(&keys.symbols, &flat)
                            .iter()
                            .flat_map(|a| with_handles(substitute(&p.ty, a))),
                    );
                }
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
        let spelled: Vec<String> = tys.iter().map(|t| keys.ty(t, &k.cx)).collect();
        out.push((format!("{prefix}({})", spelled.join(",")), tys));
    }
    out
}

/// Whether `a` and `b` make the same JS call: the same kind, name and
/// `@js`, with parameters matched by position.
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
            .map(|j| match j {
                JsEntry::Args(t) => JsEntry::Args(t.iter().map(|e| telem(e, &at)).collect()),
                JsEntry::Super(t) => JsEntry::Super(t.iter().map(|e| telem(e, &at)).collect()),
                JsEntry::Let(x, e) => JsEntry::Let(x.clone(), expr(e, &at)),
                JsEntry::Cancel(e) => JsEntry::Cancel(expr(e, &at)),
                j => j.clone(),
            })
            .collect();
        (m.kind.clone(), m.is_static, js)
    };
    norm(a) == norm(b)
}

fn telem(e: &Telem, at: &dyn Fn(&str) -> String) -> Telem {
    match e {
        Telem::Param(p) => Telem::Param(at(p)),
        Telem::Spread(p) => Telem::Spread(at(p)),
        Telem::Fill { param, fields } => Telem::Fill {
            param: at(param),
            fields: fields
                .iter()
                .map(|(f, x)| (f.clone(), expr(x, at)))
                .collect(),
        },
        Telem::Expr(x) => Telem::Expr(expr(x, at)),
        e => e.clone(),
    }
}

fn expr(e: &Expr, at: &dyn Fn(&str) -> String) -> Expr {
    match e {
        Expr::Ref { path, call } => Expr::Ref {
            path: match path.as_slice() {
                [p, rest @ ..] => std::iter::once(at(p)).chain(rest.iter().cloned()).collect(),
                [] => Vec::new(),
            },
            call: call
                .as_ref()
                .map(|c| c.iter().map(|x| expr(x, at)).collect()),
        },
        Expr::Array(elems) => Expr::Array(elems.iter().map(|x| expr(x, at)).collect()),
        e => e.clone(),
    }
}
