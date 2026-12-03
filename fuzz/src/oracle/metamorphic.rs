//! Edits that keep an IR's meaning keep what the stages make of it: each
//! member's key, role and signature.

use std::collections::BTreeMap;

use ts_gen_abi::ir::*;
use ts_gen_abi::key::Keys;
use ts_gen_abi::layout::Layouts;
use ts_gen_abi::profile::Profile;
use ts_gen_abi::resolve::Context;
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

/// Every place a type is written, outermost only.
fn types(items: &mut [Decl], f: &mut dyn FnMut(&mut Type)) {
    fn tparams(ps: &mut [TypeParam], f: &mut dyn FnMut(&mut Type)) {
        for p in ps {
            match &mut p.bound {
                Some(Bound::Subtype(t) | Bound::KeyOf(t)) => f(t),
                Some(Bound::In(ts)) => ts.iter_mut().for_each(&mut *f),
                None => {}
            }
            p.default.iter_mut().for_each(&mut *f);
        }
    }
    fn member(m: &mut Member, f: &mut dyn FnMut(&mut Type)) {
        tparams(&mut m.tparams, f);
        m.params.iter_mut().for_each(|p| f(&mut p.ty));
        f(&mut m.result);
    }
    for d in items {
        match d {
            Decl::Namespace(n) => types(&mut n.items, f),
            Decl::Module(m) => types(&mut m.items, f),
            Decl::Class(c) => {
                tparams(&mut c.tparams, f);
                for parent in &mut c.extends {
                    parent.args.iter_mut().for_each(&mut *f);
                }
                for a in &mut c.assoc {
                    for (key, t) in &mut a.rows {
                        f(key);
                        f(t);
                    }
                }
                c.members.iter_mut().for_each(|m| member(m, f));
            }
            Decl::Enum(e) => {
                for arm in &mut e.arms {
                    arm.payload.iter_mut().for_each(&mut *f);
                }
                e.members.iter_mut().for_each(|m| member(m, f));
            }
            Decl::Member(m) => member(m, f),
            Decl::Alias(a) => {
                tparams(&mut a.tparams, f);
                f(&mut a.ty);
            }
        }
    }
}

/// `t` with each alias reference written out. The generator's names are
/// each declared once, so an alias is found by its name alone.
fn written_out(t: &Type, aliases: &BTreeMap<String, Alias>) -> Type {
    t.map(&|t| {
        let Type::Named(r) = t else {
            return None;
        };
        let a = aliases.get(r.path.segments.last()?)?;
        let args: Vec<Type> = r.args.iter().map(|t| written_out(t, aliases)).collect();
        let body = a.ty.map(&|t| match t {
            Type::Named(r) if r.path.base == Base::Lexical && r.args.is_empty() => {
                let [name] = r.path.segments.as_slice() else {
                    return None;
                };
                let i = a.tparams.iter().position(|p| p.name == *name)?;
                args.get(i).cloned()
            }
            _ => None,
        });
        Some(written_out(&body, aliases))
    })
}

fn alias(src: &mut Source) -> Result<(), Failure> {
    let ir = valid::ir(src);
    let profile = profile::profile(src);
    stage(&text::print(&ir));
    let mut edited = ir.clone();
    let mut aliases = BTreeMap::new();
    containers(&mut edited.items, &mut |items| {
        items.retain(|d| match d {
            Decl::Alias(a) => {
                aliases.insert(a.name.clone(), a.clone());
                false
            }
            _ => true,
        })
    });
    types(&mut edited.items, &mut |t| *t = written_out(t, &aliases));
    same(&ir, &edited, &profile, "with its aliases written out")
}

fn spelling(src: &mut Source) -> Result<(), Failure> {
    let ir = valid::ir(src);
    let printed = text::print(&ir);
    stage(&printed);
    let keys = Keys::new(&ir);
    for k in keys.members() {
        let m = k.member;
        for t in m.params.iter().map(|p| &p.ty).chain([&m.result]) {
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
