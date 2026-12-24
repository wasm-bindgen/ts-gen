//! Every type reference and enum in lowered declarations, for the passes
//! that rewrite them once lowering is done.

use ts_gen_abi::ir as abi;

pub(super) fn retain_members(items: &mut Vec<abi::Decl>, f: &mut impl FnMut(&abi::Member) -> bool) {
    items.retain(|d| !matches!(d, abi::Decl::Member(m) if !f(m)));
    for d in items {
        match d {
            abi::Decl::Namespace(n) => retain_members(&mut n.items, f),
            abi::Decl::Module(m) => retain_members(&mut m.items, f),
            abi::Decl::Class(c) => c.members.retain(|m| f(m)),
            abi::Decl::Enum(e) => e.members.retain(|m| f(m)),
            abi::Decl::Member(_) | abi::Decl::Alias(_) | abi::Decl::Struct(_) => {}
        }
    }
}

/// Each class and interface, in every namespace and module.
pub(super) fn classes(items: &mut [abi::Decl], f: &mut impl FnMut(&mut abi::Class)) {
    for d in items {
        match d {
            abi::Decl::Namespace(n) => classes(&mut n.items, f),
            abi::Decl::Module(m) => classes(&mut m.items, f),
            abi::Decl::Class(c) => f(c),
            abi::Decl::Enum(_)
            | abi::Decl::Member(_)
            | abi::Decl::Alias(_)
            | abi::Decl::Struct(_) => {}
        }
    }
}

/// The meta of each declaration, member and struct field, and of each
/// enum arm, for which the flag is set.
pub(super) fn metas(items: &mut [abi::Decl], f: &mut impl FnMut(&mut abi::Meta, bool)) {
    for d in items {
        match d {
            abi::Decl::Namespace(n) => {
                f(&mut n.meta, false);
                metas(&mut n.items, f);
            }
            abi::Decl::Module(m) => {
                f(&mut m.meta, false);
                metas(&mut m.items, f);
            }
            abi::Decl::Class(c) => {
                f(&mut c.meta, false);
                c.members.iter_mut().for_each(|m| f(&mut m.meta, false));
            }
            abi::Decl::Enum(e) => {
                f(&mut e.meta, false);
                e.arms.iter_mut().for_each(|a| f(&mut a.meta, true));
                e.members.iter_mut().for_each(|m| f(&mut m.meta, false));
            }
            abi::Decl::Member(m) => f(&mut m.meta, false),
            abi::Decl::Alias(a) => f(&mut a.meta, false),
            abi::Decl::Struct(s) => {
                f(&mut s.meta, false);
                s.fields.iter_mut().for_each(|x| f(&mut x.meta, false));
            }
        }
    }
}

/// Each reference, innermost arguments first.
pub(super) fn decls(items: &mut [abi::Decl], f: &mut impl FnMut(&mut abi::TypeRef)) {
    for d in items {
        match d {
            abi::Decl::Namespace(n) => decls(&mut n.items, f),
            abi::Decl::Module(m) => decls(&mut m.items, f),
            abi::Decl::Class(c) => {
                tparams(&mut c.tparams, f);
                for r in c.extends.iter_mut().chain(&mut c.implements) {
                    type_ref(r, f);
                }
                for m in &mut c.members {
                    member(m, f);
                }
                for (e, t) in c.assoc.iter_mut().flat_map(|a| &mut a.rows) {
                    ty(e, f);
                    ty(t, f);
                }
            }
            abi::Decl::Enum(e) => {
                for t in e.arms.iter_mut().flat_map(|a| &mut a.payload) {
                    ty(t, f);
                }
            }
            abi::Decl::Member(m) => member(m, f),
            abi::Decl::Alias(a) => {
                tparams(&mut a.tparams, f);
                ty(&mut a.ty, f);
            }
            abi::Decl::Struct(s) => s.fields.iter_mut().for_each(|x| ty(&mut x.ty, f)),
        }
    }
}

fn member(m: &mut abi::Member, f: &mut impl FnMut(&mut abi::TypeRef)) {
    tparams(&mut m.tparams, f);
    for p in &mut m.params {
        ty(&mut p.ty, f);
    }
    ty(&mut m.result, f);
}

fn tparams(ps: &mut [abi::TypeParam], f: &mut impl FnMut(&mut abi::TypeRef)) {
    for p in ps {
        match &mut p.bound {
            Some(abi::Bound::Subtype(t)) => ty(t, f),
            Some(abi::Bound::In(ts)) => ts.iter_mut().for_each(|t| ty(t, f)),
            Some(abi::Bound::KeyOf(t)) => ty(t, f),
            None => {}
        }
    }
}

fn type_ref(r: &mut abi::TypeRef, f: &mut impl FnMut(&mut abi::TypeRef)) {
    r.args.iter_mut().for_each(|t| ty(t, f));
    f(r);
}

pub(super) fn ty(t: &mut abi::Type, f: &mut impl FnMut(&mut abi::TypeRef)) {
    use abi::Type as T;
    match t {
        T::Vec(e)
        | T::VecBox(e)
        | T::Array(e)
        | T::ArrBox(e)
        | T::Nullable(e, _)
        | T::Future(e, _)
        | T::View { elem: e, .. } => ty(e, f),
        T::Tuple(ts) | T::TupleBox(ts) | T::Union(ts) => ts.iter_mut().for_each(|t| ty(t, f)),
        T::Fn(fun) => {
            fun.params.iter_mut().for_each(|t| ty(t, f));
            ty(&mut fun.result, f);
        }
        T::Named(r) => type_ref(r, f),
        T::Index(m, k, top) => {
            ty(m, f);
            ty(k, f);
            top.iter_mut().for_each(|t| ty(t, f));
        }
        T::Lit(_)
        | T::Unit
        | T::Never
        | T::Scalar(_)
        | T::Str
        | T::Buffer
        | T::Any
        | T::ScalarBox(_)
        | T::StrBox
        | T::BigInt
        | T::BigIntBox
        | T::UnitBox => {}
    }
}
