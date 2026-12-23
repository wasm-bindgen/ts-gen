//! One broken rule each: an edit that takes a valid IR out of the valid
//! ones, with the validation error it earns.
//!
//! A type edit picks its site among every type nested anywhere in the IR,
//! so a rule is checked wherever a type can stand, not only where the
//! validator's own tests put it.

use ts_gen_abi::ir::*;

use crate::source::Source;

pub struct Mutation {
    pub name: &'static str,
    /// What the validator says of it: a part of one error's message.
    pub rule: &'static str,
    /// Applies the edit, or leaves the IR alone when it has no site for it.
    pub apply: fn(&mut Ir, &mut Source) -> bool,
}

/// Where a type stands.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Site {
    /// An imported member's own parameter.
    ImportParam,
    ExportParam,
    /// A member's result.
    Result,
    /// Inside another type, a payload, or an alias's body.
    Nested,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Owner {
    /// A container's item: top level, a namespace or a module.
    Free,
    Class,
    Enum,
}

/// Every member, with what declares it and whether it's an export.
pub fn each_member(ir: &mut Ir, f: &mut dyn FnMut(&mut Member, Owner, bool)) {
    fn items(list: &mut [Decl], export: bool, f: &mut dyn FnMut(&mut Member, Owner, bool)) {
        for d in list {
            match d {
                Decl::Namespace(n) => items(&mut n.items, n.export || export, f),
                Decl::Module(m) => items(&mut m.items, false, f),
                Decl::Class(c) => {
                    for m in &mut c.members {
                        f(m, Owner::Class, c.export);
                    }
                }
                Decl::Enum(e) => {
                    for m in &mut e.members {
                        f(m, Owner::Enum, false);
                    }
                }
                Decl::Member(m) => {
                    let export = m.export || export;
                    f(m, Owner::Free, export)
                }
                Decl::Alias(_) => {}
            }
        }
    }
    items(&mut ir.items, false, f)
}

pub fn each_enum(ir: &mut Ir, f: &mut dyn FnMut(&mut Enum)) {
    fn items(list: &mut [Decl], f: &mut dyn FnMut(&mut Enum)) {
        for d in list {
            match d {
                Decl::Namespace(n) => items(&mut n.items, f),
                Decl::Module(m) => items(&mut m.items, f),
                Decl::Enum(e) => f(e),
                _ => {}
            }
        }
    }
    items(&mut ir.items, f)
}

/// What states an attribute.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Stated {
    /// A declaration that isn't a member: a container, a type or an alias.
    Decl,
    Member,
    Arm,
    /// An arm that names another. The validator takes no attribute on
    /// one, and says so in place of any arm's rule, so no edit is of one.
    Alias,
}

/// What every declaration, member and enum arm states of itself.
pub fn each_meta(ir: &mut Ir, f: &mut dyn FnMut(&mut Meta, Stated)) {
    fn items(list: &mut [Decl], f: &mut dyn FnMut(&mut Meta, Stated)) {
        for d in list {
            match d {
                Decl::Namespace(n) => {
                    f(&mut n.meta, Stated::Decl);
                    items(&mut n.items, f);
                }
                Decl::Module(m) => {
                    f(&mut m.meta, Stated::Decl);
                    items(&mut m.items, f);
                }
                Decl::Class(c) => {
                    f(&mut c.meta, Stated::Decl);
                    for m in &mut c.members {
                        f(&mut m.meta, Stated::Member);
                    }
                }
                Decl::Enum(e) => {
                    f(&mut e.meta, Stated::Decl);
                    for a in &mut e.arms {
                        let alias = matches!(a.value, Some(ArmValue::Alias(_)));
                        f(&mut a.meta, if alias { Stated::Alias } else { Stated::Arm });
                    }
                    for m in &mut e.members {
                        f(&mut m.meta, Stated::Member);
                    }
                }
                Decl::Alias(a) => f(&mut a.meta, Stated::Decl),
                Decl::Member(m) => f(&mut m.meta, Stated::Member),
            }
        }
    }
    items(&mut ir.items, f)
}

/// `t` and every type nested in it, outermost first. The element of a
/// `T[]`, a `Vec<T>` or a view is a scalar's place, not a type's, so the
/// walk stops there. What a `?` applies to isn't a site either: the rules
/// of `?` read the two together, and report the outer one.
fn each_nested(t: &mut Type, site: Site, f: &mut dyn FnMut(&mut Type, Site)) {
    f(t, site);
    let mut t = t;
    while let Type::Nullable(inner, _) = t {
        t = inner;
    }
    let mut inner = |t: &mut Type| each_nested(t, Site::Nested, f);
    match t {
        Type::Array(t) | Type::ArrBox(t) | Type::Future(t, _) => inner(t),
        Type::Tuple(ts) | Type::TupleBox(ts) => ts.iter_mut().for_each(inner),
        Type::Fn(fun) => {
            fun.params.iter_mut().for_each(&mut inner);
            inner(&mut fun.result);
        }
        Type::Named(r) => r.args.iter_mut().for_each(inner),
        _ => {}
    }
}

/// Every type a value can have: members' parameters and results, enum
/// payloads and alias bodies, and the types inside them.
pub fn each_type(ir: &mut Ir, f: &mut dyn FnMut(&mut Type, Site)) {
    each_member(ir, &mut |m, _, export| {
        let param = match export {
            true => Site::ExportParam,
            false => Site::ImportParam,
        };
        for p in &mut m.params {
            each_nested(&mut p.ty, param, f);
        }
        each_nested(&mut m.result, Site::Result, f);
    });
    each_enum(ir, &mut |e| {
        for arm in &mut e.arms {
            for t in &mut arm.payload {
                each_nested(t, Site::Nested, f);
            }
        }
    });
    fn aliases(list: &mut [Decl], f: &mut dyn FnMut(&mut Type, Site)) {
        for d in list {
            match d {
                Decl::Namespace(n) => aliases(&mut n.items, f),
                Decl::Module(m) => aliases(&mut m.items, f),
                Decl::Alias(a) => each_nested(&mut a.ty, Site::Nested, f),
                _ => {}
            }
        }
    }
    aliases(&mut ir.items, f)
}

/// A walk over an IR's sites of one kind, each with where it stands.
type Each<T, X> = fn(&mut Ir, &mut dyn FnMut(&mut T, X));

/// Edits one of the sites `each` visits that `want` takes, chosen by `src`.
fn one<T, X: Copy>(
    ir: &mut Ir,
    src: &mut Source,
    each: Each<T, X>,
    want: &dyn Fn(&T, X) -> bool,
    edit: &mut dyn FnMut(&mut T),
) -> bool {
    let mut count = 0;
    each(ir, &mut |t, x| count += usize::from(want(t, x)));
    if count == 0 {
        return false;
    }
    let (pick, mut at) = (src.below(count), 0);
    each(ir, &mut |t, x| {
        if want(t, x) {
            if at == pick {
                edit(t);
            }
            at += 1;
        }
    });
    true
}

fn members(ir: &mut Ir, f: &mut dyn FnMut(&mut Member, (Owner, bool))) {
    each_member(ir, &mut |m, o, e| f(m, (o, e)))
}

fn enums(ir: &mut Ir, f: &mut dyn FnMut(&mut Enum, ())) {
    each_enum(ir, &mut |e| f(e, ()))
}

fn classes(ir: &mut Ir, f: &mut dyn FnMut(&mut Class, ())) {
    fn items(list: &mut [Decl], f: &mut dyn FnMut(&mut Class, ())) {
        for d in list {
            match d {
                Decl::Namespace(n) => items(&mut n.items, f),
                Decl::Module(m) => items(&mut m.items, f),
                Decl::Class(c) => f(c, ()),
                _ => {}
            }
        }
    }
    items(&mut ir.items, f)
}

/// Edits what a declaration or a member states, wherever a feature goes.
fn featured(ir: &mut Ir, src: &mut Source, edit: &mut dyn FnMut(&mut Meta)) -> bool {
    let want = |_: &Meta, on| matches!(on, Stated::Decl | Stated::Member);
    one(ir, src, each_meta, &want, edit)
}

/// Gives a class an associated type (§13) that states what `edit` adds:
/// a row per element of a parameter's bound, so it breaks no other rule.
fn associated(ir: &mut Ir, src: &mut Source, edit: &mut dyn FnMut(&mut Meta)) -> bool {
    let bound = |c: &Class| {
        c.tparams.iter().find_map(|p| match &p.bound {
            Some(Bound::In(set)) => Some((p.name.clone(), set.clone())),
            _ => None,
        })
    };
    let want = |c: &Class, _| bound(c).is_some();
    one(ir, src, classes, &want, &mut |c| {
        let (param, set) = bound(c).unwrap();
        let mut meta = Meta::default();
        edit(&mut meta);
        c.assoc.push(Assoc {
            meta,
            name: "Of".into(),
            param,
            rows: set.into_iter().map(|key| (key, Type::Str)).collect(),
        });
    })
}

/// Puts `bad` in place of a type, anywhere one stands.
fn put(ir: &mut Ir, src: &mut Source, bad: Type) -> bool {
    one(ir, src, each_type, &|_, _| true, &mut |t| *t = bad.clone())
}

/// Puts `bad` where a type isn't an import's own parameter.
fn put_off_param(ir: &mut Ir, src: &mut Source, bad: Type) -> bool {
    let want = |_: &Type, site| site != Site::ImportParam;
    one(ir, src, each_type, &want, &mut |t| *t = bad.clone())
}

fn nullable(t: Type) -> Type {
    Type::Nullable(Box::new(t), false)
}

fn arr(t: Type) -> Type {
    Type::Array(Box::new(t))
}

fn view() -> Type {
    Type::View {
        mutable: false,
        elem: Box::new(Type::Scalar(Scalar::U8)),
    }
}

fn mut_view() -> Type {
    Type::View {
        mutable: true,
        elem: Box::new(Type::Scalar(Scalar::U8)),
    }
}

fn literal(src: &mut Source) -> Type {
    Type::Lit(literal_value(src))
}

fn literal_value(src: &mut Source) -> Literal {
    match src.below(3) {
        0 => Literal::Bool(src.flip()),
        1 => Literal::Int(src.byte() as i64 - 128),
        _ => Literal::Str("key".into()),
    }
}

fn plain(ir: &mut Ir, src: &mut Source, edit: &mut dyn FnMut(&mut Member)) -> bool {
    one(ir, src, members, &|_, _| true, edit)
}

fn literal_arm(a: &Arm) -> bool {
    a.meta.attrs.js.literal().is_some()
}

pub const MUTATIONS: &[Mutation] = &[
    Mutation {
        name: "nullable-unit",
        rule: "`unit?` is invalid",
        apply: |ir, src| put(ir, src, nullable(Type::Unit)),
    },
    Mutation {
        name: "array-of-unit",
        rule: "an array element can't be `unit`",
        apply: |ir, src| put(ir, src, arr(Type::Unit)),
    },
    Mutation {
        name: "union-as-a-type",
        rule: "a union is a declared enum",
        apply: |ir, src| {
            put(
                ir,
                src,
                Type::Union(vec![Type::Str, Type::Scalar(Scalar::F64)]),
            )
        },
    },
    Mutation {
        name: "union-as-an-element",
        rule: "a union is a declared enum",
        apply: |ir, src| {
            let bad = arr(Type::Union(vec![Type::Str, Type::Scalar(Scalar::F64)]));
            put(ir, src, bad)
        },
    },
    Mutation {
        name: "never-as-a-value",
        rule: "`never` is only a result",
        apply: |ir, src| put(ir, src, arr(Type::Never)),
    },
    Mutation {
        name: "never-as-a-parameter",
        rule: "`never` is only a result",
        apply: |ir, src| {
            let want = |_: &Type, site| matches!(site, Site::ImportParam | Site::ExportParam);
            one(ir, src, each_type, &want, &mut |t| *t = Type::Never)
        },
    },
    Mutation {
        name: "literal-as-a-parameter-or-result",
        rule: "is a literal type, whose one value doesn't cross",
        apply: |ir, src| {
            let bad = literal(src);
            let want = |_: &Type, site| site != Site::Nested;
            one(ir, src, each_type, &want, &mut |t| *t = bad.clone())
        },
    },
    Mutation {
        name: "literal-as-an-element",
        rule: "is a literal type, whose one value doesn't cross",
        apply: |ir, src| {
            let bad = arr(literal(src));
            put(ir, src, bad)
        },
    },
    Mutation {
        name: "nullable-never",
        rule: "`never?` is invalid",
        apply: |ir, src| put(ir, src, nullable(Type::Never)),
    },
    Mutation {
        name: "empty-over-the-pair",
        rule: "a type's empties are",
        apply: |ir, src| {
            let pair = Type::Nullable(Box::new(nullable(Type::Str)), true);
            let bad = Type::Nullable(Box::new(pair), src.flip());
            put(ir, src, bad)
        },
    },
    Mutation {
        name: "empty-out-of-order",
        rule: "a type's empties are",
        apply: |ir, src| {
            let null = src.flip();
            let inner = Type::Nullable(Box::new(Type::Str), null);
            let bad = Type::Nullable(Box::new(inner), null && src.flip());
            put(ir, src, bad)
        },
    },
    Mutation {
        name: "vec-of-a-non-element",
        rule: "the element must be a typed-array type",
        apply: |ir, src| {
            let elem = match src.below(4) {
                0 => Type::Scalar(Scalar::Bool),
                1 => Type::Scalar(Scalar::I53),
                2 => Type::Str,
                _ => Type::Vec(Box::new(Type::Scalar(Scalar::U8))),
            };
            let bad = match src.flip() {
                false => Type::Vec(Box::new(elem)),
                true => Type::VecBox(Box::new(elem)),
            };
            put(ir, src, bad)
        },
    },
    Mutation {
        name: "view-off-an-import-parameter",
        rule: "is only an import parameter type",
        apply: |ir, src| {
            let bad = match src.flip() {
                false => view(),
                true => mut_view(),
            };
            put_off_param(ir, src, bad)
        },
    },
    Mutation {
        name: "view-nested",
        rule: "is only an import parameter type",
        apply: |ir, src| {
            let bad = match src.below(3) {
                0 => arr(view()),
                1 => Type::Tuple(vec![mut_view()]),
                _ => Type::Fn(Box::new(FnType {
                    params: vec![view()],
                    rest: false,
                    result: Type::Unit,
                    throws: None,
                })),
            };
            put(ir, src, bad)
        },
    },
    Mutation {
        name: "view-nullable-twice",
        rule: "a view takes one empty",
        apply: |ir, src| {
            let want = |_: &Type, site| site == Site::ImportParam;
            let bad = match src.flip() {
                false => view(),
                true => mut_view(),
            };
            one(ir, src, each_type, &want, &mut |t| {
                *t = nullable(nullable(bad.clone()))
            })
        },
    },
    Mutation {
        name: "undeclared-type",
        rule: "`Missing` isn't declared",
        apply: |ir, src| put(ir, src, Type::named(["Missing"])),
    },
    Mutation {
        name: "undeclared-nested-type",
        rule: "`ns.Missing` isn't declared",
        apply: |ir, src| put(ir, src, Type::named(["ns", "Missing"])),
    },
    Mutation {
        name: "arguments-to-a-plain-type",
        rule: "takes 0 type arguments",
        apply: |ir, src| {
            let bad = Type::Named(TypeRef {
                path: Path::err(),
                args: vec![Type::Str],
            });
            put(ir, src, bad)
        },
    },
    Mutation {
        name: "built-in-path-head",
        rule: "starts with the built-in `str`",
        apply: |ir, src| put(ir, src, Type::named(["str", "X"])),
    },
    Mutation {
        name: "rest-of-a-non-array",
        rule: "a rest parameter is an `arr<T>` or `Arr<T>`",
        apply: |ir, src| {
            let last = match src.flip() {
                false => Type::Scalar(Scalar::U8),
                true => Type::Vec(Box::new(Type::Scalar(Scalar::U8))),
            };
            let bad = Type::Fn(Box::new(FnType {
                params: vec![Type::Str, last],
                rest: true,
                result: Type::Unit,
                throws: None,
            }));
            put(ir, src, bad)
        },
    },
    Mutation {
        name: "future-of-an-undeclared-error",
        rule: "isn't declared",
        apply: |ir, src| {
            let bad = Type::Future(Box::new(Type::Str), Path::new(["Missing"]));
            put(ir, src, bad)
        },
    },
    Mutation {
        name: "throws-undeclared",
        rule: "isn't declared",
        apply: |ir, src| plain(ir, src, &mut |m| m.throws = Some(Path::new(["Missing"]))),
    },
    Mutation {
        name: "throws-never",
        rule: "`never` is only a `future`'s error",
        apply: |ir, src| plain(ir, src, &mut |m| m.throws = Some(Path::never())),
    },
    Mutation {
        name: "static-free-member",
        rule: "`static` applies to class members",
        apply: |ir, src| {
            let want = |_: &Member, (o, _): (Owner, bool)| o == Owner::Free;
            one(ir, src, members, &want, &mut |m| m.is_static = true)
        },
    },
    Mutation {
        name: "free-constructor",
        rule: "a constructor must be inside a class",
        apply: |ir, src| {
            let want = |m: &Member, (o, _): (Owner, bool)| {
                o == Owner::Free && matches!(m.kind, MemberKind::Method(_))
            };
            one(ir, src, members, &want, &mut |m| {
                m.kind = MemberKind::New(None);
                m.tparams.clear();
                m.result = Type::Unit;
            })
        },
    },
    Mutation {
        name: "getter-of-unit",
        rule: "needs a result",
        apply: |ir, src| {
            let want = |m: &Member, _| matches!(m.kind, MemberKind::Get(_));
            one(ir, src, members, &want, &mut |m| m.result = Type::Unit)
        },
    },
    Mutation {
        name: "setter-of-nothing",
        rule: "must give its one value",
        apply: |ir, src| {
            let want = |m: &Member, _| {
                matches!(m.kind, MemberKind::Set(_)) && m.meta.attrs.js.args().is_none()
            };
            one(ir, src, members, &want, &mut |m| m.params.clear())
        },
    },
    Mutation {
        name: "setter-of-a-spread",
        rule: "takes the one value",
        apply: |ir, src| {
            let want = |m: &Member, _| matches!(m.kind, MemberKind::Set(_)) && !m.params.is_empty();
            one(ir, src, members, &want, &mut |m| {
                let p = &mut m.params[0];
                (p.ty, p.once, p.unshared) = (arr(Type::Str), false, false);
                let spread = Expr::Spread(p.name.clone());
                m.meta.attrs.js.retain(|j| !matches!(j, JsEntry::Args(_)));
                m.meta.attrs.js.push(JsEntry::Args(vec![spread]));
            })
        },
    },
    Mutation {
        name: "export-in-a-class",
        rule: "`export` marks top-level members",
        apply: |ir, src| {
            let want = |_: &Member, (o, _): (Owner, bool)| o == Owner::Class;
            one(ir, src, members, &want, &mut |m| m.export = true)
        },
    },
    Mutation {
        name: "parameter-twice",
        rule: "is declared twice",
        apply: |ir, src| {
            let want =
                |m: &Member, _| !m.params.is_empty() && !matches!(m.kind, MemberKind::Set(_));
            one(ir, src, members, &want, &mut |m| {
                let mut again = m.params[0].clone();
                again.ty = Type::Str;
                (again.once, again.unshared) = (false, false);
                m.params.push(again);
            })
        },
    },
    Mutation {
        name: "once-on-a-non-callback",
        rule: "`@once` applies to a callback parameter",
        apply: |ir, src| {
            let want = |m: &Member, (_, export): (Owner, bool)| !export && !m.params.is_empty();
            one(ir, src, members, &want, &mut |m| {
                let p = &mut m.params[0];
                (p.ty, p.once, p.unshared) = (Type::Str, true, false);
            })
        },
    },
    Mutation {
        name: "unshared-on-a-non-view",
        rule: "`@js(unshared)` applies to a view",
        apply: |ir, src| {
            let want = |m: &Member, _| !m.params.is_empty();
            one(ir, src, members, &want, &mut |m| {
                let p = &mut m.params[0];
                (p.ty, p.once, p.unshared) = (Type::Str, false, true);
            })
        },
    },
    Mutation {
        name: "fallback-on-a-member",
        rule: "`@fallback` goes on an enum arm",
        apply: |ir, src| plain(ir, src, &mut |m| m.meta.attrs.fallback = true),
    },
    Mutation {
        name: "once-on-a-member",
        rule: "`@once` goes inline on a callback parameter",
        apply: |ir, src| plain(ir, src, &mut |m| m.meta.attrs.once = true),
    },
    Mutation {
        name: "feature-of-no-name",
        rule: "`@feature(\"\")` names no feature",
        apply: |ir, src| featured(ir, src, &mut |m| m.attrs.feature.push(String::new())),
    },
    Mutation {
        name: "feature-twice",
        rule: "`@feature(\"again\")` is stated twice",
        apply: |ir, src| {
            // Around the features it has: a name is stated once in the list.
            featured(ir, src, &mut |m| {
                m.attrs.feature.insert(0, "again".into());
                m.attrs.feature.push("again".into());
            })
        },
    },
    Mutation {
        name: "feature-on-an-arm",
        rule: "`@feature` goes on a declaration or a member",
        apply: |ir, src| {
            let want = |_: &Meta, on| on == Stated::Arm;
            one(ir, src, each_meta, &want, &mut |m| {
                m.attrs.feature.push("f".into())
            })
        },
    },
    Mutation {
        name: "feature-on-an-associated-type",
        rule: "go on the class of an associated type",
        apply: |ir, src| associated(ir, src, &mut |m| m.attrs.feature.push("f".into())),
    },
    Mutation {
        name: "deprecated-on-an-associated-type",
        rule: "go on the class of an associated type",
        apply: |ir, src| {
            associated(ir, src, &mut |m| {
                m.attrs.deprecated = Some(Deprecated::default())
            })
        },
    },
    Mutation {
        name: "deprecated-with-an-empty-note",
        rule: "`@deprecated(\"\")` says nothing",
        apply: |ir, src| {
            let note = Some(String::new());
            one(ir, src, each_meta, &|_, _| true, &mut |m| {
                m.attrs.deprecated = Some(Deprecated { note: note.clone() })
            })
        },
    },
    Mutation {
        name: "literal-on-a-member",
        rule: "a literal goes on an enum arm",
        apply: |ir, src| {
            let literal = literal_value(src);
            plain(ir, src, &mut |m| {
                m.meta.attrs.js.push(JsEntry::Literal(literal.clone()))
            })
        },
    },
    Mutation {
        name: "dotted-rename",
        rule: "must be one non-empty segment",
        apply: |ir, src| {
            let bad = *src.pick(&["a.b", ""]);
            let want = |m: &Member, _| m.meta.attrs.js.rename().is_none();
            one(ir, src, members, &want, &mut |m| {
                m.meta.attrs.js.push(JsEntry::Name(bad.into()))
            })
        },
    },
    Mutation {
        name: "two-renames",
        rule: "more than one `@js(name ...)`",
        apply: |ir, src| {
            plain(ir, src, &mut |m| {
                m.meta.attrs.js.push(JsEntry::Name("a".into()));
                m.meta.attrs.js.push(JsEntry::Name("b".into()));
            })
        },
    },
    Mutation {
        name: "argument-twice",
        rule: "appears more than once",
        apply: |ir, src| {
            let want = |m: &Member, _| !m.params.is_empty();
            one(ir, src, members, &want, &mut |m| {
                let name = m.params[0].name.clone();
                m.meta.attrs.js.retain(|j| !matches!(j, JsEntry::Args(_)));
                let mut elems = m.args().into_owned();
                elems.insert(0, Expr::name(name));
                m.meta.attrs.js.push(JsEntry::Args(elems));
            })
        },
    },
    Mutation {
        name: "argument-of-no-parameter",
        rule: "`nope` isn't a parameter",
        apply: |ir, src| {
            plain(ir, src, &mut |m| {
                m.meta.attrs.js.retain(|j| !matches!(j, JsEntry::Args(_)));
                let mut elems = m.args().into_owned();
                elems.insert(0, Expr::name("nope"));
                m.meta.attrs.js.push(JsEntry::Args(elems));
            })
        },
    },
    Mutation {
        name: "exported-getter",
        rule: "can't be a module export",
        apply: |ir, src| {
            let want = |m: &Member, _| m.export;
            one(ir, src, members, &want, &mut |m| {
                m.kind = MemberKind::Get(m.kind.name().unwrap_or("x").to_string());
                m.tparams.clear();
                m.params.clear();
                m.meta.attrs.js.clear();
                m.result = Type::Str;
            })
        },
    },
    Mutation {
        name: "unit-arm-without-a-literal",
        rule: "needs its JS literal",
        apply: |ir, src| {
            let want = |e: &Enum, _| e.carrier.is_none() && e.arms.iter().any(literal_arm);
            one(ir, src, enums, &want, &mut |e| {
                let arm = e.arms.iter_mut().find(|a| literal_arm(a)).unwrap();
                arm.meta.attrs.js.clear();
            })
        },
    },
    Mutation {
        name: "null-literal",
        rule: "`null` is an empty",
        apply: |ir, src| {
            let want = |e: &Enum, _| e.carrier.is_none() && e.arms.iter().any(literal_arm);
            one(ir, src, enums, &want, &mut |e| {
                let arm = e.arms.iter_mut().find(|a| literal_arm(a)).unwrap();
                arm.meta.attrs.js = vec![JsEntry::Literal(Literal::Null)];
            })
        },
    },
    Mutation {
        name: "literal-twice",
        rule: "both have the literal",
        apply: |ir, src| {
            let want = |e: &Enum, _| e.arms.iter().any(literal_arm);
            one(ir, src, enums, &want, &mut |e| {
                let mut again = e.arms.iter().find(|a| literal_arm(a)).unwrap().clone();
                again.name = "Again".into();
                e.arms.insert(0, again);
            })
        },
    },
    Mutation {
        name: "fallback-first",
        rule: "must be the last arm",
        apply: |ir, src| {
            let want = |e: &Enum, _| e.arms.len() > 1 && e.arms.last().unwrap().meta.attrs.fallback;
            one(ir, src, enums, &want, &mut |e| {
                let fallback = e.arms.pop().unwrap();
                e.arms.insert(0, fallback);
            })
        },
    },
    Mutation {
        name: "two-fallbacks",
        rule: "more than one `@fallback`",
        apply: |ir, src| {
            let want = |e: &Enum, _| e.arms.last().is_some_and(|a| a.meta.attrs.fallback);
            one(ir, src, enums, &want, &mut |e| {
                let mut again = e.arms.last().unwrap().clone();
                again.name = "Again".into();
                e.arms.push(again);
            })
        },
    },
    Mutation {
        name: "carrier-arm-without-a-value",
        rule: "needs a numeric value",
        apply: |ir, src| {
            let want = |e: &Enum, _| e.carrier.is_some() && !e.arms.is_empty();
            one(ir, src, enums, &want, &mut |e| e.arms[0].value = None)
        },
    },
    Mutation {
        name: "carrier-value-out-of-range",
        rule: "doesn't fit",
        apply: |ir, src| {
            let want = |e: &Enum, _| {
                matches!(
                    e.carrier,
                    Some(Scalar::U8 | Scalar::I8 | Scalar::U16 | Scalar::I16)
                ) && !e.arms.is_empty()
            };
            one(ir, src, enums, &want, &mut |e| {
                e.arms[0].value = Some(ArmValue::Int(70_000))
            })
        },
    },
    Mutation {
        name: "carrier-value-twice",
        rule: "already has",
        apply: |ir, src| {
            let want = |e: &Enum, _| e.carrier.is_some() && !e.arms.is_empty();
            one(ir, src, enums, &want, &mut |e| {
                let mut again = e.arms[0].clone();
                again.name = "Again".into();
                e.arms.push(again);
            })
        },
    },
    Mutation {
        name: "carrier-arm-with-a-payload",
        rule: "can't have a payload",
        apply: |ir, src| {
            let want = |e: &Enum, _| e.carrier.is_some() && !e.arms.is_empty();
            one(ir, src, enums, &want, &mut |e| {
                e.arms[0].payload = vec![Type::Str]
            })
        },
    },
    Mutation {
        name: "arm-name-twice",
        rule: "appears twice",
        apply: |ir, src| {
            let want = |e: &Enum, _| e.carrier.is_none() && e.arms.iter().any(literal_arm);
            one(ir, src, enums, &want, &mut |e| {
                let mut again = e.arms.iter().find(|a| literal_arm(a)).unwrap().clone();
                again.meta.attrs.js = vec![JsEntry::Literal(Literal::Str("another".into()))];
                e.arms.insert(0, again);
            })
        },
    },
    Mutation {
        name: "alias-to-a-missing-arm",
        rule: "names `.Missing`",
        apply: |ir, src| {
            let want = |e: &Enum, _| e.carrier.is_none() && !e.arms.is_empty();
            one(ir, src, enums, &want, &mut |e| {
                e.arms.insert(
                    0,
                    Arm {
                        meta: Meta::default(),
                        name: "Alias".into(),
                        payload: Vec::new(),
                        value: Some(ArmValue::Alias("Missing".into())),
                    },
                );
            })
        },
    },
    Mutation {
        name: "enum-extends-itself",
        rule: "extends itself",
        apply: |ir, src| {
            let want = |e: &Enum, _| e.carrier.is_none() && e.extends.is_empty();
            one(ir, src, enums, &want, &mut |e| {
                e.extends.push(Path::new([e.name.as_str()]));
            })
        },
    },
    Mutation {
        name: "enum-extends-undeclared",
        rule: "which isn't declared",
        apply: |ir, src| {
            let want = |e: &Enum, _| e.carrier.is_none();
            one(ir, src, enums, &want, &mut |e| {
                e.extends.push(Path::new(["Missing"]));
            })
        },
    },
    Mutation {
        name: "type-declared-twice",
        rule: "is declared twice",
        apply: |ir, _| {
            let again = ir.items.iter().find_map(|d| match d {
                Decl::Class(c) => Some(Decl::Class(Class {
                    members: Vec::new(),
                    extends: Vec::new(),
                    implements: Vec::new(),
                    export: false,
                    ..c.clone()
                })),
                _ => None,
            });
            ir.items.extend(again.clone());
            again.is_some()
        },
    },
    Mutation {
        name: "built-in-declaration-name",
        rule: "is a built-in type name",
        apply: |ir, src| {
            let name = *src.pick(BUILTIN_TYPE_NAMES);
            ir.items.push(Decl::Class(Class {
                meta: Meta::default(),
                kind: ClassKind::Interface,
                export: false,
                name: name.into(),
                tparams: Vec::new(),
                extends: Vec::new(),
                implements: Vec::new(),
                assoc: Vec::new(),
                members: Vec::new(),
            }));
            true
        },
    },
    Mutation {
        name: "class-extends-two",
        rule: "it extends one, and implements interfaces",
        apply: |ir, src| {
            let want = |c: &Class, _| c.kind == ClassKind::Class && c.extends.len() == 1;
            one(ir, src, classes, &want, &mut |c| {
                c.extends.push(c.extends[0].clone())
            })
        },
    },
    Mutation {
        name: "class-extends-an-interface",
        rule: "which it implements",
        apply: |ir, src| {
            let want = |c: &Class, _| {
                c.kind == ClassKind::Class && c.extends.is_empty() && !c.implements.is_empty()
            };
            one(ir, src, classes, &want, &mut |c| {
                c.extends.push(c.implements.remove(0))
            })
        },
    },
    Mutation {
        name: "class-implements-a-class",
        rule: "which is no interface",
        apply: |ir, src| {
            let want = |c: &Class, _| c.kind == ClassKind::Class && !c.extends.is_empty();
            one(ir, src, classes, &want, &mut |c| {
                c.implements.push(c.extends[0].clone())
            })
        },
    },
    Mutation {
        name: "implemented-member-missing",
        rule: "it declares each member of an interface it implements",
        apply: |ir, src| {
            // The generator's declarations each have a name of their own.
            let mut implemented = Vec::new();
            classes(ir, &mut |c, _| {
                let names = c.implements.iter().filter_map(|i| i.path.segments.last());
                implemented.extend(names.cloned());
            });
            let want =
                |c: &Class, _| c.kind == ClassKind::Interface && implemented.contains(&c.name);
            one(ir, src, classes, &want, &mut |c| {
                c.members.push(Member {
                    meta: Meta::default(),
                    export: false,
                    is_static: false,
                    kind: MemberKind::Get("lacked".into()),
                    tparams: Vec::new(),
                    params: Vec::new(),
                    result: Type::Str,
                    throws: None,
                })
            })
        },
    },
    Mutation {
        name: "module-exports-undeclared",
        rule: "which it doesn't declare",
        apply: |ir, _| {
            module(ir, &mut |m| {
                let exports = m.exports.get_or_insert_with(Vec::new);
                exports.push(ExportName {
                    name: "Missing".into(),
                    alias: None,
                });
                true
            })
        },
    },
    Mutation {
        name: "module-exports-twice",
        rule: "` twice",
        apply: |ir, _| {
            module(ir, &mut |m| {
                let Some(exports) = &mut m.exports else {
                    return false;
                };
                let again = exports.first().cloned();
                exports.extend(again.clone());
                again.is_some()
            })
        },
    },
    Mutation {
        name: "module-value-not-exported",
        rule: "has no JS value",
        apply: |ir, _| {
            module(ir, &mut |m| {
                let value = m.items.iter().any(|d| match d {
                    Decl::Class(c) => c.kind == ClassKind::Class,
                    Decl::Member(_) => true,
                    _ => false,
                });
                value && m.exports.take().is_some()
            })
        },
    },
    Mutation {
        name: "export-in-a-module",
        rule: "can't export",
        apply: |ir, _| {
            module(ir, &mut |m| {
                m.items.iter_mut().any(|d| match d {
                    Decl::Member(member) if matches!(member.kind, MemberKind::Method(_)) => {
                        member.export = true;
                        true
                    }
                    _ => false,
                })
            })
        },
    },
];

fn module(ir: &mut Ir, edit: &mut dyn FnMut(&mut Module) -> bool) -> bool {
    ir.items.iter_mut().any(|d| match d {
        Decl::Module(m) => edit(m),
        _ => false,
    })
}
