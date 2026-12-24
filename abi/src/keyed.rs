//! Type-level keys (§13): literal types, `K in keyof M` and `M[K]`.

use std::collections::{HashMap, HashSet};

use crate::ir::*;
use crate::resolve::{Context, Location, Symbols, Target, TypeDecl};

/// The type a literal type's value has.
pub fn base(l: &Literal) -> Type {
    match l {
        Literal::Str(_) => Type::Str,
        Literal::Int(_) | Literal::Float(_) => Type::Scalar(Scalar::F64),
        Literal::Bool(_) => Type::Scalar(Scalar::Bool),
        Literal::Null => Type::Unit,
    }
}

/// What a type maps its keys to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Map {
    /// A declaration's properties, its own before its parents': a closed
    /// key set.
    Closed(Vec<(String, Type)>),
    /// An `@js(index)` getter's value, under any key.
    Open(Type),
}

/// The bound of the type parameter `t` names, innermost first.
pub fn bound<'a>(sym: &Symbols<'_>, t: &Type, cx: &Context<'a>) -> Option<&'a Bound> {
    let Type::Named(r) = t else { return None };
    let [name] = &r.path.segments[..] else {
        return None;
    };
    if !matches!(sym.resolve(&r.path, cx), Some(Target::TypeParam)) {
        return None;
    }
    let p = cx.bounds.iter().rev().find(|p| p.name == *name)?;
    p.bound.as_ref()
}

/// Whether `t` names a type parameter bounded `in keyof`.
pub fn is_key(sym: &Symbols<'_>, t: &Type, cx: &Context<'_>) -> bool {
    matches!(bound(sym, t, cx), Some(Bound::KeyOf(_)))
}

/// The map `m` is: a class or interface, an alias of one, or a type
/// parameter bounded by one. Its types read in `cx`.
pub fn map(sym: &Symbols<'_>, m: &Type, cx: &Context<'_>) -> Option<Map> {
    let (props, open) = fields_at(sym, m, cx, false, 0)?;
    Some(open.map_or(Map::Closed(props), Map::Open))
}

/// The properties of a type, its own before its parents', and the value
/// of the first `@js(index)` getter among them.
pub type Fields = (Vec<(String, Type)>, Option<Type>);

/// What a fill of `m` sets (§7): each property under the name JS has for
/// it, its getter's `@js(name = ...)`, else the getter's own, and the
/// value of an `@js(index)` getter, which any other field holds. A
/// property under a symbol has no name.
pub fn js_fields(sym: &Symbols<'_>, m: &Type, cx: &Context<'_>) -> Option<Fields> {
    fields_at(sym, m, cx, true, 0)
}

fn fields_at(
    sym: &Symbols<'_>,
    m: &Type,
    cx: &Context<'_>,
    js: bool,
    depth: usize,
) -> Option<Fields> {
    if depth > 32 {
        return None;
    }
    let Type::Named(r) = m else { return None };
    match sym.resolve(&r.path, cx)? {
        Target::TypeParam => match bound(sym, m, cx)? {
            Bound::Subtype(t) => fields_at(sym, t, cx, js, depth + 1),
            _ => None,
        },
        Target::Decl(_, TypeDecl::Alias(_)) => {
            let (_, u) = sym.unfold(r, cx)?;
            fields_at(sym, &u, cx, js, depth + 1)
        }
        Target::Decl(_, TypeDecl::Class(c)) => {
            let ccx = sym.inside(&r.path, cx)?.with_class(c);
            let none = HashMap::new();
            let mut subst = HashMap::new();
            for (i, p) in c.tparams.iter().enumerate() {
                let t = match (r.args.get(i), &p.default) {
                    (Some(t), _) => sym.absolute(t, cx, &none),
                    (None, Some(d)) => sym.absolute(d, &ccx, &subst),
                    (None, None) => Type::Any,
                };
                subst.insert(p.name.as_str(), t);
            }
            let mut props: Vec<(String, Type)> = Vec::new();
            let mut open = None;
            for m in c.members.iter().filter(|m| !m.is_static) {
                if m.indexing() == Some(Indexing::Get) && open.is_none() {
                    let v = match &m.result {
                        Type::Nullable(v, _) => v,
                        v => v,
                    };
                    open = Some(sym.absolute(v, &ccx, &subst));
                }
                if let MemberKind::Get(n) = &m.kind {
                    let attrs = &m.meta.attrs.js;
                    let name = match js {
                        true if attrs.symbol().is_some() => continue,
                        true => attrs.rename().unwrap_or(n),
                        false => n,
                    };
                    props.push((name.into(), sym.absolute(&m.result, &ccx, &subst)));
                }
            }
            for e in &c.extends {
                let parent = sym.absolute(&Type::Named(e.clone()), &ccx, &subst);
                let Some((ps, o)) = fields_at(sym, &parent, cx, js, depth + 1) else {
                    continue;
                };
                for p in ps {
                    if !props.iter().any(|q| q.0 == p.0) {
                        props.push(p);
                    }
                }
                open = open.or(o);
            }
            Some((props, open))
        }
        _ => None,
    }
}

fn key_name(l: &Literal) -> Option<String> {
    match l {
        Literal::Str(s) => Some(s.clone()),
        Literal::Int(n) => Some(n.to_string()),
        _ => None,
    }
}

/// `m[key]`: the type of that property, reading in `cx`.
pub fn index(sym: &Symbols<'_>, m: &Type, key: &Literal, cx: &Context<'_>) -> Option<Type> {
    let mut out = Vec::new();
    let t = Type::Index(Box::new(m.clone()), Box::new(Type::Lit(key.clone())), None);
    (readings(sym, &t, cx, &mut out) && out.len() == 1).then(|| out.remove(0))
}

/// Whether the lookup `t` leaves a key open: one of its chain of indexes
/// is by no literal.
pub fn open(t: &Type) -> bool {
    match t {
        Type::Index(m, k, _) => open_key(m, k),
        _ => false,
    }
}

/// [`open`], of `m[k]`.
pub fn open_key(m: &Type, k: &Type) -> bool {
    !matches!(k, Type::Lit(_)) || open(m)
}

/// The types of the properties the lookup `t` reads over the keys its
/// indexes leave open, each once; `None` where an index names no
/// property.
pub fn values(sym: &Symbols<'_>, t: &Type, cx: &Context<'_>) -> Option<Vec<Type>> {
    let mut out = Vec::new();
    readings(sym, t, cx, &mut out).then_some(out)
}

/// The classes and interfaces the one at `class`, written in `cx`,
/// extends or implements, nearest first, each by its [`Symbols::absolute_path`].
pub fn ancestors(sym: &Symbols<'_>, class: &Path, cx: &Context<'_>) -> Vec<Path> {
    let mut out = Vec::new();
    let mut level = vec![(class.clone(), sym.absolute_path(class, cx))];
    for _ in 0..32 {
        let mut next = Vec::new();
        for (written, absolute) in &level {
            // An absolute path reads from any context.
            let (path, cx) = match out.is_empty() {
                true => (written, cx.clone()),
                false => (absolute, Context::default()),
            };
            let Some(Target::Decl(_, TypeDecl::Class(c))) = sym.resolve(path, &cx) else {
                continue;
            };
            let Some(inner) = sym.inside(path, &cx) else {
                continue;
            };
            let inner = inner.with_class(c);
            for parent in c.extends.iter().chain(&c.implements) {
                next.push(sym.absolute_path(&parent.path, &inner));
            }
        }
        next.retain(|p| !out.contains(p));
        if next.is_empty() {
            break;
        }
        for p in &next {
            if !out.contains(p) {
                out.push(p.clone());
            }
        }
        level = next.into_iter().map(|p| (p.clone(), p)).collect();
    }
    out
}

/// The property of an object an instance member is, by its JS name or
/// its well-known symbol's (`@@iterator`); `None` for a static and a
/// constructor.
pub fn slot(m: &Member) -> Option<String> {
    if m.is_static || matches!(m.kind, MemberKind::New(_)) {
        return None;
    }
    let js = &m.meta.attrs.js;
    match js.symbol() {
        Some(symbol) => Some(format!("@@{symbol}")),
        None => js.rename().or(m.kind.name()).map(String::from),
    }
}

/// Whether an object needn't have the property the member `m` is (§4):
/// a method under `@js(optional)`, or a getter that reads `T?`, as an
/// absent property reads.
pub fn is_optional(m: &Member) -> bool {
    let reads_absent = |t: &Type| match t {
        Type::Nullable(_, false) => true,
        Type::Nullable(t, true) => matches!(**t, Type::Nullable(_, false)),
        _ => false,
    };
    match m.kind {
        MemberKind::Get(_) => reads_absent(&m.result),
        _ => m.meta.attrs.js.contains(&JsEntry::Optional),
    }
}

/// Each member of the class or interface `path` names in `cx`, and of
/// what it extends, to `each`: a class's are its own, which include those
/// of what it implements (§4). `through` is whether an interface's
/// parents are followed, and a class's always are. One in `seen` has
/// given its own.
pub fn inherited(
    sym: &Symbols<'_>,
    path: &Path,
    cx: &Context<'_>,
    through: bool,
    seen: &mut HashSet<(Option<usize>, Location)>,
    each: &mut impl FnMut(&Member),
) {
    // An alias names what it is of.
    let named = Type::Named(TypeRef {
        path: path.clone(),
        args: Vec::new(),
    });
    let Type::Named(TypeRef { path, .. }) = sym.head(&named, cx) else {
        return;
    };
    let (Some((loc, TypeDecl::Class(c))), Some(inside)) =
        (sym.resolve_decl(&path, cx), sym.inside(&path, cx))
    else {
        return;
    };
    if seen.len() > 4096 || !seen.insert((sym.lib_of(&path, cx), loc)) {
        return;
    }
    c.members.iter().for_each(&mut *each);
    if c.kind == ClassKind::Class || through {
        let inside = inside.with_class(c);
        for parent in &c.extends {
            inherited(sym, &parent.path, &inside, through, seen, each);
        }
    }
}

/// What a parent a class states is instead of one a class has (§4).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Unfit {
    /// A class after the one it extends.
    Second,
    /// An interface, among `extends`.
    Interface,
    /// No interface, among `implements`.
    NoInterface,
    /// An interface with this member, which neither the class nor a class
    /// it extends declares.
    Lacks(String),
}

/// Each parent of the class `c`, whose inside is `cx`, that isn't one a
/// class has (§4): whether it is among `implements`, its place there, and
/// what it is. The validator's rules, which a producer settles by too.
pub fn unfit(sym: &Symbols<'_>, c: &Class, cx: &Context<'_>) -> Vec<(bool, usize, Unfit)> {
    let kind = |r: &TypeRef| match sym.head(&Type::Named(r.clone()), cx) {
        Type::Named(r) => match sym.resolve(&r.path, cx) {
            Some(Target::Decl(_, TypeDecl::Class(p))) => Some(p.kind),
            _ => None,
        },
        _ => None,
    };
    let mut out = Vec::new();
    for (i, e) in c.extends.iter().enumerate() {
        if kind(e) == Some(ClassKind::Interface) {
            out.push((false, i, Unfit::Interface));
        } else if i > 0 {
            out.push((false, i, Unfit::Second));
        }
    }
    let mut has: HashSet<String> = c.members.iter().filter_map(slot).collect();
    let mut seen = HashSet::new();
    for e in &c.extends {
        let mut own = |m: &Member| has.extend(slot(m));
        inherited(sym, &e.path, cx, false, &mut seen, &mut own);
    }
    for (i, parent) in c.implements.iter().enumerate() {
        if kind(parent) != Some(ClassKind::Interface) {
            out.push((true, i, Unfit::NoInterface));
            continue;
        }
        // A property is optional where any declaration of it is.
        let (mut lacks, mut optional) = (Vec::new(), HashSet::new());
        let mut need = |m: &Member| {
            let Some(slot) = slot(m) else { return };
            if is_optional(m) {
                optional.insert(slot);
            } else if !has.contains(&slot) {
                lacks.push(slot);
            }
        };
        inherited(sym, &parent.path, cx, true, &mut HashSet::new(), &mut need);
        if let Some(slot) = lacks.into_iter().find(|s| !optional.contains(s)) {
            out.push((true, i, Unfit::Lacks(slot)));
        }
    }
    out
}

/// The types `t` is over the keys its indexes leave open; `false` when an
/// index names no property.
fn readings(sym: &Symbols<'_>, t: &Type, cx: &Context<'_>, out: &mut Vec<Type>) -> bool {
    let Type::Index(m, k, _) = t else {
        if !out.contains(t) {
            out.push(t.clone());
        }
        return true;
    };
    let mut ms = Vec::new();
    if !readings(sym, m, cx, &mut ms) {
        return false;
    }
    for m in ms {
        let found: Vec<Type> = match (map(sym, &m, cx), &**k) {
            (Some(Map::Open(v)), _) => vec![v],
            (Some(Map::Closed(ps)), Type::Lit(l)) => {
                let name = key_name(l);
                match ps.into_iter().find(|p| Some(&p.0) == name.as_ref()) {
                    Some(p) => vec![p.1],
                    None => return false,
                }
            }
            (Some(Map::Closed(ps)), _) => ps.into_iter().map(|p| p.1).collect(),
            (None, _) => return false,
        };
        for t in found {
            if !readings(sym, &t, cx, out) {
                return false;
            }
        }
    }
    true
}

/// `t` as an erasing reading has it (§13): a literal type and a key
/// parameter as the base type, and `M[K] = T` as the `T` it states. A
/// lookup by literals alone is its property. A union's literal arm is an
/// arm, and stays (§8).
pub fn erased(sym: &Symbols<'_>, t: &Type, cx: &Context<'_>) -> Type {
    t.map(&|t| match t {
        Type::Lit(l) => Some(base(l)),
        Type::Union(arms) => {
            let arm = |a: &Type| match a {
                Type::Lit(_) => a.clone(),
                a => erased(sym, a, cx),
            };
            Some(Type::Union(arms.iter().map(arm).collect()))
        }
        Type::Named(r) if r.args.is_empty() && is_key(sym, t, cx) => Some(Type::Str),
        Type::Index(_, _, Some(top)) => Some(erased(sym, top, cx)),
        Type::Index(..) => Some(match values(sym, t, cx).as_deref() {
            Some([one]) => erased(sym, one, cx),
            _ => Type::Any,
        }),
        _ => None,
    })
}

/// Whether `t` mentions a literal type, a key parameter or an index:
/// what an erasing reading has another type for.
pub fn is_keyed(sym: &Symbols<'_>, t: &Type, cx: &Context<'_>) -> bool {
    erased(sym, t, cx) != *t
}

/// `m` as an erasing reading has it (§13), when it is keyed: its key
/// parameters dropped and its types [`erased`]. It is still called by the
/// key of `m`.
pub fn erased_member(sym: &Symbols<'_>, m: &Member, cx: &Context<'_>) -> Option<Member> {
    let key = |p: &TypeParam| matches!(p.bound, Some(Bound::KeyOf(_)));
    let keyed = m.tparams.iter().any(key)
        || m.params.iter().any(|p| is_keyed(sym, &p.ty, cx))
        || is_keyed(sym, &m.result, cx);
    keyed.then(|| Member {
        tparams: m.tparams.iter().filter(|p| !key(p)).cloned().collect(),
        params: m
            .params
            .iter()
            .map(|p| Param {
                ty: erased(sym, &p.ty, cx),
                ..p.clone()
            })
            .collect(),
        result: erased(sym, &m.result, cx),
        ..m.clone()
    })
}
