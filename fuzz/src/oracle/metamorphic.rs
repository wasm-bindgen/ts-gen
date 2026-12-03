//! Edits that keep an IR's meaning keep what the stages make of it: each
//! member's key, role and signature.

use std::collections::BTreeMap;

use ts_gen_abi::ir::*;
use ts_gen_abi::key::Keys;
use ts_gen_abi::layout::Layouts;
use ts_gen_abi::profile::Profile;
use ts_gen_abi::resolve::{Context, Target};
use ts_gen_abi::text;
use ts_gen_abi::validate::validate;

use crate::gen::{profile, valid};
use crate::{stage, Failure, Oracle, Source};

pub const ORDER: Oracle = Oracle {
    name: "order-invariant",
    about: "declarations in another order have the same keys and signatures",
    check: order,
    cost: 4,
};

pub const ALIAS: Oracle = Oracle {
    name: "alias-transparent",
    about: "an IR with its aliases written out has the same keys and signatures",
    check: alias,
    cost: 4,
};

pub const SPELLING: Oracle = Oracle {
    name: "spelling-reads-back",
    about: "a type's canonical spelling parses, to a type spelled the same",
    check: spelling,
    cost: 1,
};

/// Each member's role and signature, by key.
fn surface(ir: &Ir, profile: &Profile) -> Result<BTreeMap<String, String>, String> {
    validate(ir).map_err(|es| {
        let lines: Vec<String> = es.iter().map(ToString::to_string).collect();
        lines.join("\n")
    })?;
    let keys = Keys::new(ir);
    let l = Layouts::new(ir, profile);
    let mut out = BTreeMap::new();
    for k in keys.members() {
        let sig = match l.member(&k, &[]) {
            Ok(s) => format!("{s:?}"),
            Err(e) => format!("no layout: {e}"),
        };
        out.insert(k.key.clone(), format!("{:?} {sig}", k.role));
    }
    Ok(out)
}

/// Where two renderings part: each from a little before their first
/// difference.
pub(crate) fn difference<'a>(a: &'a str, b: &'a str) -> (&'a str, &'a str) {
    let same = a.bytes().zip(b.bytes()).take_while(|(x, y)| x == y).count();
    let mut from = same.saturating_sub(60);
    while !a.is_char_boundary(from) {
        from -= 1;
    }
    let upto = |s: &'a str| {
        let mut end = (from + 240).min(s.len());
        while !s.is_char_boundary(end) {
            end -= 1;
        }
        &s[from..end]
    };
    (upto(a), upto(b))
}

/// `edited` means what `ir` does.
fn same(ir: &Ir, edited: &Ir, profile: &Profile, what: &str) -> Result<(), Failure> {
    let input = format!("{}\n// {what}:\n{}", text::print(ir), text::print(edited));
    let fail = |m: String| Failure::new(format!("{what}, the IR differs\n{m}"), &input);
    let before = surface(ir, profile).map_err(|e| fail(format!("it was invalid\n{e}")))?;
    let after = surface(edited, profile).map_err(|e| fail(format!("it's invalid\n{e}")))?;
    for (key, sig) in &before {
        match after.get(key) {
            Some(s) if s == sig => {}
            Some(s) => {
                let (was, is) = difference(sig, s);
                return Err(fail(format!("`{key}` was\n{was}\nand is\n{is}")));
            }
            None => return Err(fail(format!("`{key}` is gone"))),
        }
    }
    match after.keys().find(|k| !before.contains_key(*k)) {
        Some(key) => Err(fail(format!("`{key}` is new"))),
        None => Ok(()),
    }
}

/// Every list of declarations: the top level's, a namespace's, a module's.
fn containers(items: &mut Vec<Decl>, f: &mut dyn FnMut(&mut Vec<Decl>)) {
    f(items);
    for d in items {
        match d {
            Decl::Namespace(n) => containers(&mut n.items, f),
            Decl::Module(m) => containers(&mut m.items, f),
            _ => {}
        }
    }
}

fn order(src: &mut Source) -> Result<(), Failure> {
    let ir = valid::ir(src);
    let profile = profile::profile(src);
    stage(&text::print(&ir));
    let mut edited = ir.clone();
    containers(&mut edited.items, &mut |items| {
        for i in 1..items.len() {
            items.swap(i, i - src.below(i + 1));
        }
    });
    same(&ir, &edited, &profile, "reordered")
}

/// Every place a type is written, outermost only, with the type
/// parameters in scope there.
fn types(items: &mut [Decl], f: &mut dyn FnMut(&mut Type, &[String])) {
    type Visit<'f> = &'f mut dyn FnMut(&mut Type, &[String]);
    fn names(scope: &[String], ps: &[TypeParam]) -> Vec<String> {
        let own = ps.iter().map(|p| p.name.clone());
        scope.iter().cloned().chain(own).collect()
    }
    fn tparams(ps: &mut [TypeParam], scope: &[String], f: Visit<'_>) {
        for p in ps {
            match &mut p.bound {
                Some(Bound::Subtype(t) | Bound::KeyOf(t)) => f(t, scope),
                Some(Bound::In(ts)) => ts.iter_mut().for_each(|t| f(t, scope)),
                None => {}
            }
            p.default.iter_mut().for_each(|t| f(t, scope));
        }
    }
    fn member(m: &mut Member, scope: &[String], f: Visit<'_>) {
        let scope = names(scope, &m.tparams);
        tparams(&mut m.tparams, &scope, f);
        m.params.iter_mut().for_each(|p| f(&mut p.ty, &scope));
        f(&mut m.result, &scope);
    }
    for d in items {
        match d {
            Decl::Namespace(n) => types(&mut n.items, f),
            Decl::Module(m) => types(&mut m.items, f),
            Decl::Class(c) => {
                let scope = names(&[], &c.tparams);
                tparams(&mut c.tparams, &scope, f);
                for parent in &mut c.extends {
                    parent.args.iter_mut().for_each(|t| f(t, &scope));
                }
                for a in &mut c.assoc {
                    for (key, t) in &mut a.rows {
                        f(key, &scope);
                        f(t, &scope);
                    }
                }
                c.members.iter_mut().for_each(|m| member(m, &scope, f));
            }
            Decl::Enum(e) => {
                for arm in &mut e.arms {
                    arm.payload.iter_mut().for_each(|t| f(t, &[]));
                }
                e.members.iter_mut().for_each(|m| member(m, &[], f));
            }
            Decl::Member(m) => member(m, &[], f),
            Decl::Alias(a) => {
                let scope = names(&[], &a.tparams);
                tparams(&mut a.tparams, &scope, f);
                f(&mut a.ty, &scope);
            }
        }
    }
}

/// The alias `r` names, where no type parameter in `scope` has its name
/// (§4). The generator's declarations each have a name of their own, so an
/// alias is found by its name alone.
fn aliased<'a>(
    r: &TypeRef,
    aliases: &'a BTreeMap<String, Alias>,
    scope: &[String],
) -> Option<&'a Alias> {
    let name = r.path.segments.last()?;
    let param = r.path.base == Base::Lexical && r.path.segments.len() == 1 && scope.contains(name);
    aliases.get(name).filter(|_| !param)
}

/// IR.md §9's table: `t` under a `?`, or under a `!` when `null`. A `?`
/// replaces the empties under it, and a `!` over a `?` is `?!`.
fn under(t: Type, null: bool) -> Type {
    let (t, undefined) = match t {
        Type::Nullable(t, true) => match *t {
            Type::Nullable(t, false) => (*t, true),
            t => (t, false),
        },
        Type::Nullable(t, false) => (*t, true),
        t => (t, false),
    };
    let wrap = |t, null| Type::Nullable(Box::new(t), null);
    match (null, undefined) {
        (false, _) => wrap(t, false),
        (true, false) => wrap(t, true),
        (true, true) => wrap(wrap(t, false), true),
    }
}

/// `t` with each alias reference written out, an empty applying to what
/// is under it.
fn written_out(t: &Type, aliases: &BTreeMap<String, Alias>, scope: &[String]) -> Type {
    t.map(&|t| {
        let r = match t {
            Type::Nullable(t, null) => return Some(under(written_out(t, aliases, scope), *null)),
            Type::Named(r) => r,
            _ => return None,
        };
        let a = aliased(r, aliases, scope)?;
        let args: Vec<Type> = r
            .args
            .iter()
            .map(|t| written_out(t, aliases, scope))
            .collect();
        let own: Vec<String> = a.tparams.iter().map(|p| p.name.clone()).collect();
        let body = written_out(&a.ty, aliases, &own);
        Some(placed(&body, &own, &args, scope))
    })
}

/// An alias's `body` where it's used: its `own` parameters as `args`, and
/// what else it names, which it names from where it's declared, past a
/// type parameter of the same name in `scope` (§4).
fn placed(body: &Type, own: &[String], args: &[Type], scope: &[String]) -> Type {
    let path = |p: &Path| match p.segments.as_slice() {
        [name] if p.base == Base::Lexical && scope.contains(name) => Path::rooted([name.as_str()]),
        _ => p.clone(),
    };
    let place = |t: &Type| placed(t, own, args, scope);
    body.map(&|t| match t {
        Type::Named(r) => {
            let param = match r.path.segments.as_slice() {
                [name] if r.path.base == Base::Lexical && r.args.is_empty() => {
                    own.iter().position(|p| p == name)
                }
                _ => None,
            };
            Some(match param.and_then(|i| args.get(i)) {
                Some(arg) => arg.clone(),
                None => Type::Named(TypeRef {
                    path: path(&r.path),
                    args: r.args.iter().map(place).collect(),
                }),
            })
        }
        Type::Future(value, error) => Some(Type::Future(Box::new(place(value)), path(error))),
        Type::Fn(f) => Some(Type::Fn(Box::new(FnType {
            params: f.params.iter().map(place).collect(),
            rest: f.rest,
            result: place(&f.result),
            throws: f.throws.as_ref().map(path),
        }))),
        _ => None,
    })
}

fn alias(src: &mut Source) -> Result<(), Failure> {
    let ir = valid::ir(src);
    let profile = profile::profile(src);
    stage(&text::print(&ir));
    transparent(&ir, &profile)
}

/// `ir` means what it does with its aliases written out. A recursive
/// alias stays: its back-edge has no other spelling (§3).
fn transparent(ir: &Ir, profile: &Profile) -> Result<(), Failure> {
    let mut edited = ir.clone();
    let mut aliases = BTreeMap::new();
    containers(&mut edited.items, &mut |items| {
        for d in items.iter() {
            if let Decl::Alias(a) = d {
                aliases.insert(a.name.clone(), a.clone());
            }
        }
    });
    let reaches = |from: &Alias, to: &str| {
        let (mut seen, mut todo) = (vec![from.name.clone()], vec![from]);
        while let Some(a) = todo.pop() {
            let scope: Vec<String> = a.tparams.iter().map(|p| p.name.clone()).collect();
            let mut found = false;
            a.ty.walk(&mut |t| {
                let Type::Named(r) = t else { return };
                let Some(next) = aliased(r, &aliases, &scope) else {
                    return;
                };
                found |= next.name == to;
                if !seen.contains(&next.name) {
                    seen.push(next.name.clone());
                    todo.push(next);
                }
            });
            if found {
                return true;
            }
        }
        false
    };
    let recursive: Vec<String> = aliases
        .values()
        .filter(|a| reaches(a, &a.name))
        .map(|a| a.name.clone())
        .collect();
    aliases.retain(|name, _| !recursive.contains(name));
    containers(&mut edited.items, &mut |items| {
        items.retain(|d| !matches!(d, Decl::Alias(a) if aliases.contains_key(&a.name)))
    });
    types(&mut edited.items, &mut |t, scope| {
        *t = written_out(t, &aliases, scope)
    });
    same(ir, &edited, profile, "with its aliases written out")
}

fn spelling(src: &mut Source) -> Result<(), Failure> {
    let ir = valid::ir(src);
    let printed = text::print(&ir);
    stage(&printed);
    let keys = Keys::new(&ir);
    for k in keys.members() {
        let m = k.member;
        for t in m.params.iter().map(|p| &p.ty).chain([&m.result]) {
            // Gap: a recursive alias's spelling reads back as its
            // unrolling, and a type parameter's as the declaration of its
            // name (README, "Gaps").
            let mut gap = false;
            t.walk(&mut |t| {
                let Type::Named(r) = t else { return };
                let symbols = &keys.symbols;
                let declared = symbols.resolve(&r.path, &Context::default()).is_some();
                gap |= match symbols.resolve(&r.path, &k.cx) {
                    Some(Target::TypeParam) => declared,
                    Some(Target::Decl(loc, _)) => symbols.recursive(loc),
                    _ => false,
                };
            });
            if gap {
                continue;
            }
            let spelled = keys.ty(t, &k.cx);
            let fail = |m: String| {
                Failure::new(
                    format!(
                        "a canonical spelling doesn't read back\n{m}\n\n`{spelled}`, in {}",
                        k.key
                    ),
                    &printed,
                )
            };
            let read =
                text::parse_type(&spelled).map_err(|e| fail(format!("it doesn't parse: {e}")))?;
            let again = keys.ty(&read, &Context::default());
            if again != spelled {
                return Err(fail(format!("it reads as `{again}`")));
            }
        }
    }
    Ok(())
}
