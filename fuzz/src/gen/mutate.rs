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

fn constant(m: &Member) -> bool {
    matches!(m.kind, MemberKind::Const(..))
}

/// A constant to put where none may be, of a name the generator gives
/// nothing.
fn added(is_static: bool) -> Member {
    Member {
        meta: Meta::default(),
        export: false,
        is_static,
        kind: MemberKind::Const("LOCAL".into(), Literal::Int(1)),
        tparams: Vec::new(),
        params: Vec::new(),
        result: Type::Scalar(Scalar::U8),
        throws: None,
    }
}

fn holds_constant(items: &[Decl]) -> bool {
    items.iter().any(|d| match d {
        Decl::Namespace(n) => holds_constant(&n.items),
        Decl::Class(c) => c.members.iter().any(constant),
        Decl::Enum(e) => e.members.iter().any(constant),
        Decl::Member(m) => constant(m),
        Decl::Module(_) | Decl::Alias(_) | Decl::Struct(_) => false,
    })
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
                Decl::Alias(_) | Decl::Struct(_) => {}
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
    /// A struct's field.
    Field,
    /// An arm that names another. The validator takes no attribute on
    /// one, and says so in place of any arm's rule, so no edit is of one.
    Alias,
}

/// What every declaration, member, enum arm and field states of itself.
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
                Decl::Struct(s) => {
                    f(&mut s.meta, Stated::Decl);
                    for field in &mut s.fields {
                        f(&mut field.meta, Stated::Field);
                    }
                }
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
/// payloads, alias bodies and struct fields, and the types inside them. A
/// constant's is a number scalar's place.
pub fn each_type(ir: &mut Ir, f: &mut dyn FnMut(&mut Type, Site)) {
    each_member(ir, &mut |m, _, export| {
        if constant(m) {
            return;
        }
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
    fn declared(list: &mut [Decl], f: &mut dyn FnMut(&mut Type, Site)) {
        for d in list {
            match d {
                Decl::Namespace(n) => declared(&mut n.items, f),
                Decl::Module(m) => declared(&mut m.items, f),
                Decl::Alias(a) => each_nested(&mut a.ty, Site::Nested, f),
                Decl::Struct(s) => {
                    for field in &mut s.fields {
                        each_nested(&mut field.ty, Site::Nested, f);
                    }
                }
                _ => {}
            }
        }
    }
    declared(&mut ir.items, f)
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

/// Every call. A constant is a value, with rules of its own (§6).
fn members(ir: &mut Ir, f: &mut dyn FnMut(&mut Member, (Owner, bool))) {
    each_member(ir, &mut |m, o, e| {
        if !constant(m) {
            f(m, (o, e))
        }
    })
}

fn constants(ir: &mut Ir, f: &mut dyn FnMut(&mut Member, (Owner, bool))) {
    each_member(ir, &mut |m, o, e| {
        if constant(m) {
            f(m, (o, e))
        }
    })
}

/// Edits one constant of those `want` takes.
fn a_constant(
    ir: &mut Ir,
    src: &mut Source,
    want: &dyn Fn(Owner) -> bool,
    edit: &mut dyn FnMut(&mut Member),
) -> bool {
    one(ir, src, constants, &|_, (o, _)| want(o), edit)
}

fn any_constant(ir: &mut Ir, src: &mut Source, edit: &mut dyn FnMut(&mut Member)) -> bool {
    a_constant(ir, src, &|_| true, edit)
}

/// Puts what `make` gives of a constant after it, where it's declared:
/// one constant of `ir`'s, chosen by `src`.
fn beside(ir: &mut Ir, src: &mut Source, make: &dyn Fn(&Member) -> Member) -> bool {
    type Make<'f> = &'f dyn Fn(&Member) -> Member;
    // The constants before the chosen one, which is none once it's found.
    fn chosen(m: &Member, before: &mut Option<usize>) -> bool {
        if !constant(m) {
            return false;
        }
        let found = *before == Some(0);
        *before = match found {
            true => None,
            false => before.map(|n| n - 1),
        };
        found
    }
    fn members(list: &mut Vec<Member>, before: &mut Option<usize>, make: Make<'_>) {
        if let Some(at) = list.iter().position(|m| chosen(m, before)) {
            list.insert(at + 1, make(&list[at]));
        }
    }
    fn items(list: &mut Vec<Decl>, before: &mut Option<usize>, make: Make<'_>) {
        let mut found = None;
        for (at, d) in list.iter_mut().enumerate() {
            match d {
                Decl::Namespace(n) => items(&mut n.items, before, make),
                Decl::Module(m) => items(&mut m.items, before, make),
                Decl::Class(c) => members(&mut c.members, before, make),
                Decl::Enum(e) => members(&mut e.members, before, make),
                Decl::Member(m) if chosen(m, before) => found = Some((at, make(m))),
                Decl::Member(_) | Decl::Alias(_) | Decl::Struct(_) => {}
            }
        }
        if let Some((at, made)) = found {
            list.insert(at + 1, Decl::Member(made));
        }
    }
    let mut count = 0;
    constants(ir, &mut |_, _| count += 1);
    if count == 0 {
        return false;
    }
    items(&mut ir.items, &mut Some(src.below(count)), make);
    true
}

/// Each list of declarations: the top level's, a namespace's, a module's.
fn each_list(list: &mut Vec<Decl>, f: &mut dyn FnMut(&mut Vec<Decl>) -> bool) -> bool {
    if f(list) {
        return true;
    }
    list.iter_mut().any(|d| match d {
        Decl::Namespace(n) => each_list(&mut n.items, f),
        Decl::Module(m) => each_list(&mut m.items, f),
        _ => false,
    })
}

/// Numbers past what a number scalar holds exactly (§6): one under its
/// least and one over its greatest, and what a float rounds.
fn past(s: Scalar) -> Vec<Literal> {
    const SAFE: i64 = (1 << 53) - 1;
    const INTS: [i64; 16] = [
        -1,
        -129,
        128,
        256,
        -32769,
        32768,
        65536,
        -2147483649,
        2147483648,
        4294967296,
        -SAFE - 1,
        SAFE + 1,
        65505,
        16777217,
        SAFE + 2,
        i64::MAX,
    ];
    // The last is 2^63, one over an `i64`'s greatest.
    const DOUBLES: [f64; 5] = [0.5, 0.1, -65504.5, 3.5e38, 9_223_372_036_854_775_808.0];
    let ints = INTS.into_iter().map(Literal::Int);
    let doubles = DOUBLES.into_iter().map(|f| Literal::Float(Float(f)));
    ints.chain(doubles).filter(|n| !s.holds(n)).collect()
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

/// A property an index reads (§4): an instance's getter, or the reader
/// of an open map.
fn property(m: &Member) -> bool {
    let read = matches!(m.kind, MemberKind::Get(_)) || m.indexing() == Some(Indexing::Get);
    read && !m.is_static
}

/// Each declaration `named` gives a name of, by a path that names it
/// from anywhere.
fn paths(ir: &Ir, named: &dyn Fn(&Decl) -> Option<&String>) -> Vec<Path> {
    type Named<'f> = &'f dyn Fn(&Decl) -> Option<&String>;
    fn items(
        list: &[Decl],
        module: Option<&str>,
        within: &[&String],
        named: Named<'_>,
        out: &mut Vec<Path>,
    ) {
        for d in list {
            match d {
                Decl::Namespace(n) => {
                    let inner: Vec<&String> = within.iter().copied().chain([&n.name]).collect();
                    items(&n.items, module, &inner, named, out);
                }
                Decl::Module(m) => items(&m.items, Some(&m.spec), &[], named, out),
                d => {
                    let Some(name) = named(d) else { continue };
                    let path = within.iter().copied().chain([name]);
                    out.push(match module {
                        Some(spec) => Path::in_module(spec, path),
                        None => Path::rooted(path),
                    });
                }
            }
        }
    }
    let mut out = Vec::new();
    items(&ir.items, None, &[], named, &mut out);
    out
}

/// Each `type interface` (§4).
fn maps(ir: &Ir) -> Vec<Path> {
    paths(ir, &|d| match d {
        Decl::Class(c) if c.type_level => Some(&c.name),
        _ => None,
    })
}

/// A struct of `ir` (§4), chosen by `src`.
fn struct_path(ir: &Ir, src: &mut Source) -> Option<Path> {
    let structs = paths(ir, &|d| match d {
        Decl::Struct(s) => Some(&s.name),
        _ => None,
    });
    (!structs.is_empty()).then(|| src.pick(&structs).clone())
}

/// Edits a `type interface` chosen by `src`.
fn a_map(ir: &mut Ir, src: &mut Source, edit: &mut dyn FnMut(&mut Class)) -> bool {
    one(ir, src, classes, &|c, _| c.type_level, edit)
}

/// Every call a value crosses through: a `type interface` has none.
fn crossings(ir: &mut Ir, f: &mut dyn FnMut(&mut Member, ())) {
    fn items(list: &mut [Decl], f: &mut dyn FnMut(&mut Member, ())) {
        for d in list {
            let members = match d {
                Decl::Namespace(n) => {
                    items(&mut n.items, f);
                    continue;
                }
                Decl::Module(m) => {
                    items(&mut m.items, f);
                    continue;
                }
                Decl::Class(c) if !c.type_level => &mut c.members[..],
                Decl::Enum(e) => &mut e.members[..],
                Decl::Member(m) => std::slice::from_mut(m),
                Decl::Class(_) | Decl::Alias(_) | Decl::Struct(_) => continue,
            };
            let calls = members.iter_mut().filter(|m| !constant(m));
            calls.for_each(|m| f(m, ()));
        }
    }
    items(&mut ir.items, f)
}

fn structs(ir: &mut Ir, f: &mut dyn FnMut(&mut Struct, ())) {
    fn items(list: &mut [Decl], f: &mut dyn FnMut(&mut Struct, ())) {
        for d in list {
            match d {
                Decl::Namespace(n) => items(&mut n.items, f),
                Decl::Module(m) => items(&mut m.items, f),
                Decl::Struct(s) => f(s, ()),
                _ => {}
            }
        }
    }
    items(&mut ir.items, f)
}

/// Edits one struct.
fn a_struct(ir: &mut Ir, src: &mut Source, edit: &mut dyn FnMut(&mut Struct)) -> bool {
    one(ir, src, structs, &|_, _| true, edit)
}

/// A field `again` of a struct, of the type `ty`.
fn again(ty: Type) -> Field {
    Field {
        meta: Meta::default(),
        name: "again".into(),
        ty,
    }
}

/// Puts what `make` gives of a struct's name beside the struct, in the
/// first list that declares one.
fn beside_a_struct(ir: &mut Ir, make: &mut dyn FnMut(&mut Struct) -> Decl) -> bool {
    each_list(&mut ir.items, &mut |list| {
        let made = list.iter_mut().find_map(|d| match d {
            Decl::Struct(s) => Some(make(s)),
            _ => None,
        });
        list.extend(made.clone());
        made.is_some()
    })
}

/// Edits what a declaration, a member or a field states, wherever a
/// feature goes.
fn featured(ir: &mut Ir, src: &mut Source, edit: &mut dyn FnMut(&mut Meta)) -> bool {
    let want = |_: &Meta, on| matches!(on, Stated::Decl | Stated::Member | Stated::Field);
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
        name: "static-free-constant",
        rule: "`static` applies to class members",
        apply: |ir, src| a_constant(ir, src, &|o| o == Owner::Free, &mut |m| m.is_static = true),
    },
    Mutation {
        name: "constant-on-instances",
        rule: "a constant of a class or interface is `static`",
        apply: |ir, src| {
            a_constant(ir, src, &|o| o == Owner::Class, &mut |m| {
                m.is_static = false
            })
        },
    },
    Mutation {
        name: "enum-constant-on-instances",
        rule: "an enum's members are statics",
        apply: |ir, src| a_constant(ir, src, &|o| o == Owner::Enum, &mut |m| m.is_static = false),
    },
    Mutation {
        name: "constant-past-its-type",
        rule: "which doesn't hold",
        apply: |ir, src| {
            let pick = src.byte() as usize;
            any_constant(ir, src, &mut |m| {
                let (MemberKind::Const(_, value), Type::Scalar(s)) = (&mut m.kind, &m.result)
                else {
                    return;
                };
                let past = past(*s);
                *value = past[pick % past.len()].clone();
            })
        },
    },
    Mutation {
        name: "constant-of-no-number",
        rule: "a constant is a number",
        apply: |ir, src| {
            let bad = match src.below(3) {
                0 => Literal::Str("1".into()),
                1 => Literal::Bool(src.flip()),
                _ => Literal::Null,
            };
            any_constant(ir, src, &mut |m| {
                if let MemberKind::Const(_, value) = &mut m.kind {
                    *value = bad.clone();
                }
            })
        },
    },
    Mutation {
        name: "constant-of-no-number-scalar",
        rule: "a constant is a number scalar",
        apply: |ir, src| {
            let bad = match src.below(6) {
                0 => Type::Scalar(Scalar::Bool),
                1 => Type::Str,
                2 => Type::BigInt,
                3 => Type::ScalarBox(Scalar::F64),
                4 => nullable(Type::Scalar(Scalar::F64)),
                _ => Type::Lit(Literal::Int(1)),
            };
            any_constant(ir, src, &mut |m| m.result = bad.clone())
        },
    },
    Mutation {
        name: "constant-with-an-attribute",
        rule: "takes no `@js(...)`",
        apply: |ir, src| {
            let entry = match src.below(3) {
                0 => JsEntry::Name("renamed".into()),
                1 => JsEntry::Getter,
                _ => JsEntry::Symbol("iterator".into()),
            };
            any_constant(ir, src, &mut |m| m.meta.attrs.js.push(entry.clone()))
        },
    },
    Mutation {
        name: "fallback-on-a-constant",
        rule: "`@fallback` goes on an enum arm",
        apply: |ir, src| any_constant(ir, src, &mut |m| m.meta.attrs.fallback = true),
    },
    Mutation {
        name: "once-on-a-constant",
        rule: "`@once` goes inline on a callback parameter",
        apply: |ir, src| any_constant(ir, src, &mut |m| m.meta.attrs.once = true),
    },
    Mutation {
        name: "exported-constant",
        rule: "`export` marks what the language provides",
        apply: |ir, src| a_constant(ir, src, &|o| o == Owner::Free, &mut |m| m.export = true),
    },
    Mutation {
        name: "constant-of-an-exported-class",
        rule: "in the exported class",
        apply: |ir, _| {
            ir.items.iter_mut().any(|d| match d {
                Decl::Class(c) if c.export => {
                    c.members.push(added(true));
                    true
                }
                _ => false,
            })
        },
    },
    Mutation {
        name: "constant-in-an-exported-namespace",
        rule: "in the exported namespace",
        apply: |ir, src| {
            // The exported namespace takes one, or one that holds some,
            // its classes' and enums' too, is exported.
            let add = src.flip();
            ir.items.iter_mut().any(|d| match d {
                Decl::Namespace(n) if add && n.export => {
                    n.items.push(Decl::Member(added(false)));
                    true
                }
                Decl::Namespace(n) if !add && !n.export && holds_constant(&n.items) => {
                    n.export = true;
                    true
                }
                _ => false,
            })
        },
    },
    Mutation {
        name: "constant-of-a-call",
        rule: "has no parameters, type parameters or `throws`",
        apply: |ir, src| {
            let part = src.below(3);
            any_constant(ir, src, &mut |m| match part {
                0 => m.throws = Some(Path::err()),
                1 => m.tparams.push(TypeParam {
                    name: "T".into(),
                    bound: None,
                    default: None,
                }),
                _ => m.params.push(Param {
                    name: "value".into(),
                    ty: Type::Str,
                    once: false,
                    unshared: false,
                    rest: false,
                    span: Span::default(),
                }),
            })
        },
    },
    Mutation {
        name: "constant-twice",
        rule: "is declared twice",
        apply: |ir, src| beside(ir, src, &|c| c.clone()),
    },
    Mutation {
        name: "constant-and-an-accessor",
        rule: "a constant is the one property of its name",
        apply: |ir, src| {
            let setter = src.flip();
            beside(ir, src, &|c| {
                let name = c.kind.name().unwrap_or_default().to_string();
                let value = Param {
                    name: "value".into(),
                    ty: c.result.clone(),
                    once: false,
                    unshared: false,
                    rest: false,
                    span: Span::default(),
                };
                let (kind, params, result) = match setter {
                    true => (MemberKind::Set(name), vec![value], Type::Unit),
                    false => (MemberKind::Get(name), Vec::new(), c.result.clone()),
                };
                Member {
                    meta: Meta::default(),
                    export: false,
                    is_static: c.is_static,
                    kind,
                    tparams: Vec::new(),
                    params,
                    result,
                    throws: None,
                }
            })
        },
    },
    Mutation {
        name: "constant-named-as-a-type",
        rule: "is both a type and a value here",
        apply: |ir, _| {
            each_list(&mut ir.items, &mut |list| {
                let ty = list.iter().find_map(|d| match d {
                    Decl::Class(Class { name, .. })
                    | Decl::Enum(Enum { name, .. })
                    | Decl::Alias(Alias { name, .. })
                    | Decl::Struct(Struct { name, .. }) => Some(name.clone()),
                    _ => None,
                });
                let named = list.iter_mut().find_map(|d| match d {
                    Decl::Member(Member {
                        kind: MemberKind::Const(name, _),
                        ..
                    }) => Some(name),
                    _ => None,
                });
                match (ty, named) {
                    (Some(ty), Some(name)) => {
                        *name = ty;
                        true
                    }
                    _ => false,
                }
            })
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
                type_level: false,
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
        name: "struct-of-no-fields",
        rule: "has no fields",
        apply: |ir, src| a_struct(ir, src, &mut |s| s.fields.clear()),
    },
    Mutation {
        name: "field-twice",
        rule: "is declared twice",
        apply: |ir, src| {
            a_struct(ir, src, &mut |s| {
                let mut twice = again(Type::Str);
                twice.name = s.fields[0].name.clone();
                s.fields.push(twice);
            })
        },
    },
    Mutation {
        name: "struct-reaches-itself",
        rule: "reaches itself through its field `again`",
        apply: |ir, src| {
            let through = src.below(10);
            a_struct(ir, src, &mut |s| {
                let me = Type::named([s.name.as_str()]);
                let boxed = |t: Type| Box::new(t);
                let function = |params, result| {
                    Type::Fn(Box::new(FnType {
                        params,
                        rest: false,
                        result,
                        throws: None,
                    }))
                };
                s.fields.push(again(match through {
                    0 => me,
                    1 => nullable(me),
                    2 => Type::Nullable(boxed(me), true),
                    3 => arr(me),
                    4 => Type::ArrBox(boxed(me)),
                    5 => Type::Tuple(vec![Type::Str, me]),
                    6 => Type::TupleBox(vec![me]),
                    7 => Type::Future(boxed(me), Path::err()),
                    8 => function(vec![me], Type::Unit),
                    _ => function(Vec::new(), me),
                }));
            })
        },
    },
    Mutation {
        name: "struct-reaches-itself-through-a-declaration",
        rule: "reaches itself through its field `again`",
        apply: |ir, src| {
            let through = src.below(3);
            beside_a_struct(ir, &mut |s| {
                let me = Type::named([s.name.as_str()]);
                s.fields.push(again(Type::named(["Loop"])));
                let (meta, name) = (Meta::default(), "Loop".to_string());
                match through {
                    0 => Decl::Alias(Alias {
                        meta,
                        name,
                        tparams: Vec::new(),
                        ty: arr(me),
                    }),
                    1 => Decl::Enum(Enum {
                        meta,
                        name,
                        carrier: None,
                        extends: Vec::new(),
                        arms: vec![Arm {
                            meta: Meta::default(),
                            name: "Back".into(),
                            payload: vec![me],
                            value: None,
                        }],
                        members: Vec::new(),
                    }),
                    _ => Decl::Struct(Struct {
                        meta,
                        name,
                        fields: vec![again(nullable(me))],
                    }),
                }
            })
        },
    },
    Mutation {
        name: "attribute-on-a-struct",
        rule: "a struct takes no `@js(...)`",
        apply: |ir, src| {
            let entry = match src.below(3) {
                0 => JsEntry::Name("renamed".into()),
                1 => JsEntry::Getter,
                _ => JsEntry::Instance(vec![InstancePred {
                    of: None,
                    props: vec![("kind".into(), Holds::There)],
                }]),
            };
            a_struct(ir, src, &mut |s| s.meta.attrs.js.push(entry.clone()))
        },
    },
    Mutation {
        name: "attribute-on-a-field",
        rule: "takes no `@js(...)`: its name is its JS property",
        apply: |ir, src| {
            let entry = match src.flip() {
                false => JsEntry::Name("renamed".into()),
                true => JsEntry::Getter,
            };
            a_struct(ir, src, &mut |s| {
                s.fields[0].meta.attrs.js.push(entry.clone())
            })
        },
    },
    Mutation {
        name: "fallback-on-a-field",
        rule: "`@fallback` goes on an enum arm",
        apply: |ir, src| a_struct(ir, src, &mut |s| s.fields[0].meta.attrs.fallback = true),
    },
    Mutation {
        name: "once-on-a-field",
        rule: "`@once` goes inline on a callback parameter",
        apply: |ir, src| a_struct(ir, src, &mut |s| s.fields[0].meta.attrs.once = true),
    },
    Mutation {
        name: "field-of-no-value",
        rule: "`never` is only a result",
        apply: |ir, src| a_struct(ir, src, &mut |s| s.fields[0].ty = Type::Never),
    },
    Mutation {
        name: "field-of-a-view",
        rule: "is only an import parameter type",
        apply: |ir, src| {
            let bad = match src.below(3) {
                0 => view(),
                1 => mut_view(),
                _ => nullable(view()),
            };
            a_struct(ir, src, &mut |s| s.fields[0].ty = bad.clone())
        },
    },
    Mutation {
        name: "field-of-a-literal",
        rule: "is a literal type, whose one value doesn't cross",
        apply: |ir, src| {
            let bad = literal(src);
            a_struct(ir, src, &mut |s| s.fields[0].ty = bad.clone())
        },
    },
    Mutation {
        name: "struct-declared-twice",
        rule: "is declared twice",
        apply: |ir, _| beside_a_struct(ir, &mut |s| Decl::Struct(s.clone())),
    },
    Mutation {
        name: "built-in-struct-name",
        rule: "a struct has no JS name to escape it with",
        apply: |ir, src| {
            let name = *src.pick(BUILTIN_TYPE_NAMES);
            ir.items.push(Decl::Struct(Struct {
                meta: Meta::default(),
                name: name.into(),
                fields: vec![again(Type::Str)],
            }));
            true
        },
    },
    Mutation {
        name: "arguments-to-a-struct",
        rule: "takes 0 type arguments",
        apply: |ir, src| {
            // The generator's declarations each have a name of their own.
            let mut names = Vec::new();
            structs(ir, &mut |s, _| names.push(s.name.clone()));
            let want = |t: &Type, _| match t {
                Type::Named(r) => r.path.segments.last().is_some_and(|n| names.contains(n)),
                _ => false,
            };
            one(ir, src, each_type, &want, &mut |t| {
                if let Type::Named(r) = t {
                    r.args.push(Type::Str);
                }
            })
        },
    },
    Mutation {
        name: "index-of-a-struct",
        rule: "is a struct, which is no map",
        apply: |ir, src| {
            let Some(path) = struct_path(ir, src) else {
                return false;
            };
            let map = Type::Named(TypeRef {
                path,
                args: Vec::new(),
            });
            let key = Type::Lit(Literal::Str("x".into()));
            let index = Type::Index(Box::new(map), Box::new(key), None);
            let bad = match src.below(3) {
                0 => index,
                1 => nullable(index),
                _ => arr(index),
            };
            match src.flip() {
                false => a_struct(ir, src, &mut |s| s.fields.push(again(bad.clone()))),
                true => {
                    let want = |m: &Member, _| matches!(m.kind, MemberKind::Method(_));
                    one(ir, src, crossings, &want, &mut |m| m.result = bad.clone())
                }
            }
        },
    },
    Mutation {
        name: "instance-of-a-struct",
        rule: "which has no JS value to test",
        apply: |ir, src| {
            let Some(path) = struct_path(ir, src) else {
                return false;
            };
            let test = JsEntry::Instance(vec![InstancePred {
                of: Some(path),
                props: Vec::new(),
            }]);
            let tested = |js: &mut Vec<JsEntry>| {
                js.retain(|j| !matches!(j, JsEntry::Instance(_)));
                js.push(test.clone());
            };
            match src.flip() {
                false => {
                    let want = |c: &Class, _| !c.type_level;
                    one(ir, src, classes, &want, &mut |c| {
                        tested(&mut c.meta.attrs.js)
                    })
                }
                // An arm's test is of its payload.
                true => {
                    let held = |a: &Arm| !a.payload.is_empty();
                    let want = |e: &Enum, _| e.arms.iter().any(held);
                    one(ir, src, enums, &want, &mut |e| {
                        let arm = e.arms.iter_mut().find(|a| held(a)).unwrap();
                        tested(&mut arm.meta.attrs.js)
                    })
                }
            }
        },
    },
    Mutation {
        name: "new-of-a-struct",
        rule: "which has no constructor",
        apply: |ir, src| {
            let Some(path) = struct_path(ir, src) else {
                return false;
            };
            // The arm of an error enum, which makes the error it tests for.
            let makes = |a: &Arm| {
                let tests = a.meta.attrs.js.instance().unwrap_or_default();
                a.payload == [Type::StrBox] && tests.iter().any(|t| t.of.is_some())
            };
            let want = |e: &Enum, _| e.arms.iter().any(makes);
            one(ir, src, enums, &want, &mut |e| {
                let js = &mut e.arms.iter_mut().find(|a| makes(a)).unwrap().meta.attrs.js;
                js.retain(|j| !matches!(j, JsEntry::New(_)));
                js.push(JsEntry::New(path.clone()));
            })
        },
    },
    Mutation {
        name: "class-extends-a-struct",
        rule: "extends the struct",
        apply: |ir, src| {
            let interface = src.flip();
            beside_a_struct(ir, &mut |s| {
                Decl::Class(Class {
                    meta: Meta::default(),
                    kind: match interface {
                        true => ClassKind::Interface,
                        false => ClassKind::Class,
                    },
                    type_level: false,
                    export: false,
                    name: "Extending".into(),
                    tparams: Vec::new(),
                    extends: vec![TypeRef {
                        path: Path::new([s.name.as_str()]),
                        args: Vec::new(),
                    }],
                    implements: Vec::new(),
                    assoc: Vec::new(),
                    members: Vec::new(),
                })
            })
        },
    },
    Mutation {
        name: "bound-by-a-struct",
        rule: "by a struct; use `in (..)`",
        apply: |ir, _| {
            beside_a_struct(ir, &mut |s| {
                Decl::Class(Class {
                    meta: Meta::default(),
                    kind: ClassKind::Interface,
                    type_level: false,
                    export: false,
                    name: "Bounded".into(),
                    tparams: vec![TypeParam {
                        name: "T".into(),
                        bound: Some(Bound::Subtype(Type::named([s.name.as_str()]))),
                        default: None,
                    }],
                    extends: Vec::new(),
                    implements: Vec::new(),
                    assoc: Vec::new(),
                    members: Vec::new(),
                })
            })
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
        name: "type-class",
        rule: "only an interface is type-level",
        apply: |ir, src| {
            let want = |c: &Class, _| c.kind == ClassKind::Class;
            one(ir, src, classes, &want, &mut |c| c.type_level = true)
        },
    },
    Mutation {
        name: "type-interface-of-a-member",
        rule: "it has its properties' getters alone",
        apply: |ir, src| {
            let want = |c: &Class, _| {
                let interface = c.kind == ClassKind::Interface && !c.type_level;
                interface && !c.members.iter().all(property)
            };
            one(ir, src, classes, &want, &mut |c| c.type_level = true)
        },
    },
    Mutation {
        name: "type-interface-with-a-member",
        rule: "it has its properties' getters alone",
        apply: |ir, src| {
            let part = src.below(4);
            a_map(ir, src, &mut |c| {
                let mut m = Member {
                    meta: Meta::default(),
                    export: false,
                    is_static: part == 0,
                    kind: MemberKind::Get("extra".into()),
                    tparams: Vec::new(),
                    params: Vec::new(),
                    result: Type::Str,
                    throws: None,
                };
                match part {
                    0 => {}
                    1 => m.kind = MemberKind::Method("extra".into()),
                    2 => {
                        m.kind = MemberKind::New(None);
                        m.result = Type::Unit;
                        let object = JsEntry::Object(Expr::object(Vec::new()));
                        m.meta.attrs.js.push(object);
                    }
                    _ => {
                        m.kind = MemberKind::Set("extra".into());
                        m.result = Type::Unit;
                        m.params.push(Param {
                            name: "value".into(),
                            ty: Type::Str,
                            once: false,
                            unshared: false,
                            rest: false,
                            span: Span::default(),
                        });
                    }
                }
                c.members.push(m);
            })
        },
    },
    Mutation {
        name: "type-interface-with-an-instance",
        rule: "has an `instance`: no value is tested for it",
        apply: |ir, src| {
            a_map(ir, src, &mut |c| {
                let of = Some(Path::new(["TypeError"]));
                let test = InstancePred {
                    of,
                    props: Vec::new(),
                };
                c.meta.attrs.js.push(JsEntry::Instance(vec![test]));
            })
        },
    },
    Mutation {
        name: "type-interface-with-an-associated-type",
        rule: "has an associated type",
        apply: |ir, src| {
            a_map(ir, src, &mut |c| {
                c.assoc.push(Assoc {
                    meta: Meta::default(),
                    name: "Of".into(),
                    param: "T".into(),
                    rows: vec![(Type::Str, Type::Str)],
                })
            })
        },
    },
    Mutation {
        name: "type-interface-as-a-value",
        rule: "is a `type interface`, which no value is",
        apply: |ir, src| {
            let maps = maps(ir);
            if maps.is_empty() {
                return false;
            }
            let map = Type::Named(TypeRef {
                path: src.pick(&maps).clone(),
                args: Vec::new(),
            });
            let result = src.flip();
            let want = |m: &Member, _| match result {
                true => matches!(m.kind, MemberKind::Method(_) | MemberKind::Get(_)),
                false => !m.params.is_empty(),
            };
            one(ir, src, crossings, &want, &mut |m| match result {
                true => m.result = map.clone(),
                false => {
                    let p = &mut m.params[0];
                    (p.ty, p.once, p.unshared) = (map.clone(), false, false);
                }
            })
        },
    },
    Mutation {
        name: "type-interface-as-a-parent",
        rule: "is a `type interface`, which no value is",
        apply: |ir, src| {
            let maps = maps(ir);
            if maps.is_empty() {
                return false;
            }
            let map = TypeRef {
                path: src.pick(&maps).clone(),
                args: Vec::new(),
            };
            let want = |c: &Class, _| !c.type_level;
            one(ir, src, classes, &want, &mut |c| match c.kind {
                ClassKind::Class => c.implements.push(map.clone()),
                ClassKind::Interface => c.extends.push(map.clone()),
            })
        },
    },
    Mutation {
        name: "type-interface-as-a-field",
        rule: "is a `type interface`, which no value is",
        apply: |ir, src| {
            let maps = maps(ir);
            if maps.is_empty() {
                return false;
            }
            let map = Type::Named(TypeRef {
                path: src.pick(&maps).clone(),
                args: Vec::new(),
            });
            let under = src.below(3);
            a_struct(ir, src, &mut |s| {
                s.fields.push(again(match under {
                    0 => map.clone(),
                    1 => nullable(map.clone()),
                    _ => arr(map.clone()),
                }))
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
        name: "module-constant-not-exported",
        rule: "has no JS value, since it isn't exported",
        apply: |ir, _| {
            module(ir, &mut |m| {
                let named = m.items.iter().find_map(|d| match d {
                    Decl::Member(Member {
                        kind: MemberKind::Const(name, _),
                        ..
                    }) => Some(name.clone()),
                    _ => None,
                });
                let (Some(name), Some(exports)) = (named, &mut m.exports) else {
                    return false;
                };
                exports.retain(|e| e.name != name);
                true
            })
        },
    },
    Mutation {
        name: "constant-of-a-module-interface",
        rule: "has no JS value, since",
        apply: |ir, _| {
            module(ir, &mut |m| {
                let exported: Vec<String> =
                    m.exports.iter().flatten().map(|e| e.name.clone()).collect();
                let local = m.items.iter_mut().find_map(|d| match d {
                    Decl::Class(c) if !exported.contains(&c.name) => Some(c),
                    _ => None,
                });
                let Some(c) = local else {
                    return false;
                };
                c.members.push(added(true));
                true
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
