//! Substitution (IR.md §9, §13): a mono variant is its member with the
//! type arguments written in, each empty applying to what's under it.
//!
//! The member written out is made here, from §9's table and not from the
//! code that substitutes, so that the two are compared and not one with
//! itself. Aliases are written out the same way, in the members that have
//! no type parameter too.

use std::collections::BTreeMap;

use ts_gen_abi::ir::*;
use ts_gen_abi::key::{Keys, Role};
use ts_gen_abi::layout::{Host, Kind, Layouts, Origin, Position, Repr, Signature};
use ts_gen_abi::resolve::Context;
use ts_gen_abi::text;
use ts_gen_abi::validate::validate;

use crate::gen::profile;
use crate::oracle::metamorphic::difference;
use crate::oracle::names::Named;
use crate::{gaps, stage, Failure, Oracle, Source};

pub const MONO: Oracle = Oracle {
    name: "mono-refines",
    about: "a mono variant has the signature of its member written out with its arguments, refines the erased one, and is the bridge's",
    check: mono,
    cost: 12,
};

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

/// `t` with each type parameter of `args` replaced by its argument, and
/// each alias by its type. The generator's names are each declared once,
/// and an alias's type names its own parameters alone.
fn written(t: &Type, args: &BTreeMap<String, Type>, aliases: &BTreeMap<String, Alias>) -> Type {
    let w = |t: &Type| written(t, args, aliases);
    let boxed = |t: &Type| Box::new(w(t));
    let list = |ts: &[Type]| ts.iter().map(w).collect::<Vec<_>>();
    match t {
        Type::Named(r) => {
            let name = &r.path.segments[0];
            let given = list(&r.args);
            match (args.get(name), aliases.get(name)) {
                (Some(arg), _) => arg.clone(),
                (None, Some(a)) => {
                    let names = a.tparams.iter().map(|p| p.name.clone());
                    written(&a.ty, &names.zip(given).collect(), aliases)
                }
                (None, None) => Type::Named(TypeRef {
                    path: r.path.clone(),
                    args: given,
                }),
            }
        }
        Type::Nullable(t, null) => under(w(t), *null),
        Type::Array(t) => Type::Array(boxed(t)),
        Type::ArrBox(t) => Type::ArrBox(boxed(t)),
        Type::Tuple(ts) => Type::Tuple(list(ts)),
        Type::Future(t, e) => Type::Future(boxed(t), e.clone()),
        Type::Fn(f) => Type::Fn(Box::new(FnType {
            params: list(&f.params),
            rest: f.rest,
            result: w(&f.result),
            throws: f.throws.clone(),
        })),
        t => t.clone(),
    }
}

/// Whether a value of `r` can be absent.
fn takes_empty(r: &Repr) -> bool {
    match &r.kind {
        Kind::Unit | Kind::Lit(_) | Kind::Never | Kind::Scalar(_) => false,
        Kind::NullScalar(..) => true,
        Kind::Enum { layout, nullable } => *nullable || layout.origin == Origin::Nested,
        Kind::Host { of, nullable } => *nullable || *of == Host::Any || of.nested(),
        Kind::Str { nullable, .. }
        | Kind::Vec { nullable, .. }
        | Kind::Array { nullable, .. }
        | Kind::Tuple { nullable, .. }
        | Kind::Handle { nullable, .. }
        | Kind::Fn { nullable, .. }
        | Kind::Erased { nullable }
        | Kind::View { nullable, .. }
        | Kind::Rec { nullable, .. } => *nullable,
    }
}

/// A type parameter's erased layout, with whether an empty is written on
/// it: `T?!` is the enum of §9 over `T?`.
fn parameter(r: &Repr) -> Option<bool> {
    match &r.kind {
        Kind::Erased { nullable } => Some(*nullable),
        Kind::Enum { layout, .. } if layout.origin == Origin::Nested => {
            let mut payloads = layout.arms.iter().flat_map(|a| &a.payload);
            payloads.any(|p| parameter(p).is_some()).then_some(true)
        }
        _ => None,
    }
}

/// Whether `mono` is `erased` with its type parameters given: the same
/// layout around each, and where an empty is written on one, a value that
/// can be absent.
fn refines(erased: &Repr, mono: &Repr) -> bool {
    if let Some(empty) = parameter(erased) {
        return !empty || takes_empty(mono);
    }
    let all =
        |a: &[Repr], b: &[Repr]| a.len() == b.len() && a.iter().zip(b).all(|(a, b)| refines(a, b));
    let around = match (&erased.kind, &mono.kind) {
        (
            Kind::Array {
                elem: a,
                carrier: c,
                nullable: n,
            },
            Kind::Array {
                elem: b,
                carrier: d,
                nullable: m,
            },
        ) => c == d && n == m && refines(a, b),
        (
            Kind::Tuple {
                elems: a,
                nullable: n,
                fields: f,
            },
            Kind::Tuple {
                elems: b,
                nullable: m,
                fields: g,
            },
        ) => n == m && f == g && all(a, b),
        (
            Kind::Fn {
                sig: a,
                provided: p,
                nullable: n,
            },
            Kind::Fn {
                sig: b,
                provided: q,
                nullable: m,
            },
        ) => {
            (p, n, a.rest, &a.throws) == (q, m, b.rest, &b.throws)
                && all(&a.params, &b.params)
                && refines(&a.result, &b.result)
        }
        (
            Kind::Enum {
                layout: a,
                nullable: n,
            },
            Kind::Enum {
                layout: b,
                nullable: m,
            },
        ) if (&a.origin, &b.origin) == (&Origin::Nested, &Origin::Nested) => {
            let arms = a.arms.iter().zip(&b.arms);
            n == m
                && a.arms.len() == b.arms.len()
                && arms
                    .into_iter()
                    .all(|(a, b)| a.name == b.name && all(&a.payload, &b.payload))
        }
        (Kind::Host { of: a, nullable: n }, Kind::Host { of: b, nullable: m }) => {
            n == m
                && match (a, b) {
                    (Host::Future { value: a, error: e }, Host::Future { value: b, error: f }) => {
                        e == f && refines(a, b)
                    }
                    (Host::Box(a), Host::Box(b)) => refines(a, b),
                    // Its type arguments are erased either way.
                    (
                        Host::Class {
                            path: a,
                            interface: i,
                            ..
                        },
                        Host::Class {
                            path: b,
                            interface: j,
                            ..
                        },
                    ) => a == b && i == j,
                    (a, b) => a == b,
                }
        }
        (a, b) => a == b,
    };
    around && erased.js_null == mono.js_null
}

fn refined(erased: &Signature, mono: &Signature) -> bool {
    let all = |a: &[Position], b: &[Position]| {
        let same = |(a, b): (&Position, &Position)| a.role == b.role && refines(&a.repr, &b.repr);
        a.len() == b.len() && a.iter().zip(b).all(same)
    };
    all(&erased.params, &mono.params)
        && all(&erased.results, &mono.results)
        && erased.throws == mono.throws
}

fn mono(src: &mut Source) -> Result<(), Failure> {
    let (ir, args) = generics(src);
    let profile = profile::profile(src);
    let given: Vec<String> = args
        .iter()
        .map(|(p, t)| format!("// {p} = {}\n", text::print_type(t)))
        .collect();
    let aliases: BTreeMap<String, Alias> = ir
        .items
        .iter()
        .filter_map(|d| match d {
            Decl::Alias(a) => Some((a.name.clone(), a.clone())),
            _ => None,
        })
        .collect();
    let mut out = ir.clone();
    out.items.retain(|d| !matches!(d, Decl::Alias(_)));
    let plain: BTreeMap<String, Type> = args
        .iter()
        .map(|(p, t)| (p.clone(), written(t, &BTreeMap::new(), &aliases)))
        .collect();
    let write = |m: &mut Member| {
        m.tparams.clear();
        for p in &mut m.params {
            p.ty = written(&p.ty, &plain, &aliases);
        }
        m.result = written(&m.result, &plain, &aliases);
    };
    for d in &mut out.items {
        match d {
            Decl::Class(c) if !c.members.is_empty() => {
                c.tparams.clear();
                c.members.iter_mut().for_each(write);
            }
            Decl::Member(m) => write(m),
            _ => {}
        }
    }
    let input = format!(
        "{}{}\n// written out:\n{}",
        given.concat(),
        text::print(&ir),
        text::print(&out)
    );
    stage(&input);
    for (ir, what) in [(&ir, "the generated IR"), (&out, "the IR written out")] {
        if let Err(es) = validate(ir) {
            let es: Vec<String> = es.iter().map(ToString::to_string).collect();
            return Err(Failure::new(
                format!("{what} is invalid\n{}", es.join("\n")),
                input,
            ));
        }
    }
    let (keys, wkeys) = (Keys::new(&ir), Keys::new(&out));
    let (l, wl) = (Layouts::new(&ir, &profile), Layouts::new(&out, &profile));
    let (members, wmembers) = (keys.members(), wkeys.members());
    assert_eq!(members.len(), wmembers.len());
    let mut variants = Named::of(&profile);
    variants.imports_only = true;
    for (k, wk) in members.iter().zip(&wmembers) {
        let tparams = k.class().into_iter().flat_map(|c| &c.tparams);
        let given: Vec<Type> = tparams
            .chain(&k.member.tparams)
            .map(|p| args[&p.name].clone())
            .collect();
        // The arguments as a mono key spells them, read back as the bridge
        // reads the key.
        let spelled: Vec<String> = given
            .iter()
            .map(|t| keys.ty(t, &Context::default()))
            .collect();
        let fail = |what: &str, m: String| {
            Failure::new(
                format!(
                    "a mono variant isn't its member written out\n{what}\n\n`{}`, with <{}>, written out `{}`\n{m}",
                    k.key,
                    spelled.join(","),
                    wk.key
                ),
                &input,
            )
        };
        let targs = match text::parse_type(&format!("T<{}>", spelled.join(","))) {
            _ if spelled.is_empty() => Vec::new(),
            Ok(Type::Named(r)) => r.args,
            Ok(t) => {
                return Err(fail(
                    "its arguments read back as another type",
                    format!("{t:?}"),
                ))
            }
            Err(e) => return Err(fail("its arguments don't read back", e.to_string())),
        };
        if targs.is_empty() && k.key != wk.key {
            return Err(fail("its key differs", String::new()));
        }
        let (mono, out) = match (l.member(k, &targs), wl.member(wk, &[])) {
            (Ok(mono), Ok(out)) => (mono, out),
            // What the profile doesn't carry, it carries neither way.
            (Err(_), Err(_)) => continue,
            (Err(e), Ok(_)) => return Err(fail("it has no layout", e.to_string())),
            (Ok(_), Err(e)) => return Err(fail("written out, it has no layout", e.to_string())),
        };
        if mono != out {
            let (mono, out) = (format!("{mono:?}"), format!("{out:?}"));
            let (is, was) = difference(&mono, &out);
            return Err(fail(
                "its signature differs",
                format!("is\n{is}\nand written out\n{was}"),
            ));
        }
        if targs.is_empty() {
            continue;
        }
        // Under `throws = status` an import's core leads with its status.
        let core = wl.lang_core(&wl.status(&out.core()));
        let owner: Vec<&str> = k.owner.into_iter().map(|o| o.name()).collect();
        let key = keys.member(&owner, k.owner.is_some(), k.member, &given, &k.cx);
        if let (Role::Import(module), Ok(core), Some(key)) = (&k.role, core, key) {
            variants.typed(&profile, module, &key, &wl.lang_ty(&core.ty));
        }
        match l.member(k, &[]) {
            Ok(erased) if refined(&erased, &mono) => {}
            Ok(erased) => {
                let (mono, erased) = (format!("{mono:?}"), format!("{erased:?}"));
                let (is, was) = difference(&mono, &erased);
                return Err(fail(
                    "the erased member doesn't take what it does",
                    format!("is\n{is}\nand erased\n{was}"),
                ));
            }
            Err(e) => return Err(fail("erased, it has no layout", e.to_string())),
        }
    }
    let what = "importing each mono variant as its member written out";
    variants.bridge(&ir, &profile, &input, what).map(|_| ())
}

const PARAMS: [&str; 3] = ["T", "U", "M"];
const MODULE: &str = "node:fuzz";

/// A generic class whose members write empties over its type parameters
/// and their own, directly, inside other types and through aliases, with
/// an argument for each parameter that has empties of its own; and
/// functions that do with their own parameter, or with none.
fn generics(src: &mut Source) -> (Ir, BTreeMap<String, Type>) {
    // `Foo` is global, or a module's, which a key qualifies it by (§3).
    let object = match src.below(3) {
        0 | 1 => Path::new(["Foo"]),
        _ => Path::in_module(MODULE, ["Foo"]),
    };
    let mut g = Generics {
        src,
        object,
        aliases: Vec::new(),
        plain: false,
    };
    let class = |name: &str, kind, tparams: &[&str], members| {
        Decl::Class(Class {
            meta: Meta::default(),
            kind,
            type_level: false,
            export: false,
            name: name.into(),
            tparams: tparams
                .iter()
                .map(|p| TypeParam {
                    name: p.to_string(),
                    bound: None,
                    default: None,
                })
                .collect(),
            extends: Vec::new(),
            implements: Vec::new(),
            assoc: Vec::new(),
            members,
        })
    };
    let declared = class("Foo", ClassKind::Class, &[], Vec::new());
    let declared = match g.object.base {
        Base::Module(_) => Decl::Module(Module {
            meta: Meta::default(),
            spec: MODULE.into(),
            items: vec![declared],
            exports: Some(vec![ExportName {
                name: "Foo".into(),
                alias: None,
            }]),
        }),
        _ => declared,
    };
    let mut items = vec![
        declared,
        class("Bar", ClassKind::Interface, &[], Vec::new()),
        class("Of", ClassKind::Class, &["V"], Vec::new()),
    ];
    for i in 0..g.src.count(3) {
        // An alias's type names no alias, so none is recursive.
        g.plain = true;
        let tparams = &["X"][..g.src.below(2)];
        let ty = g.ty(tparams, 2);
        g.plain = false;
        let tparams: Vec<TypeParam> = tparams
            .iter()
            .map(|p| TypeParam {
                name: p.to_string(),
                bound: None,
                default: None,
            })
            .collect();
        g.aliases.push((format!("A{i}"), tparams.len()));
        items.push(Decl::Alias(Alias {
            meta: Meta::default(),
            name: format!("A{i}"),
            tparams,
            ty,
        }));
    }
    let scope = &PARAMS[..1 + g.src.below(2)];
    let mut members: Vec<Member> = Vec::new();
    for i in 0..1 + g.src.count(3) {
        let mut m = g.member(format!("m{i}"), scope);
        let (plain, constructs) = (m.tparams.is_empty(), MemberKind::New(None));
        match g.src.below(6) {
            // A getter takes nothing and gives a value, and a constructor
            // its class.
            4 if plain && m.params.is_empty() && m.result != Type::Unit => {
                m.kind = MemberKind::Get(format!("m{i}"))
            }
            5 if plain && members.iter().all(|m| m.kind != constructs) => {
                (m.kind, m.result) = (constructs, Type::Unit)
            }
            _ => m.is_static = g.src.chance(48),
        }
        members.push(m);
    }
    items.push(class("C", ClassKind::Class, scope, members));
    for i in 0..g.src.count(2) {
        items.push(Decl::Member(g.member(format!("f{i}"), &[])));
    }
    let args = PARAMS.iter().map(|p| (p.to_string(), g.arg())).collect();
    let ir = Ir {
        lib: None,
        with: Vec::new(),
        items,
    };
    (ir, args)
}

struct Generics<'s, 'a> {
    src: &'s mut Source<'a>,
    /// The class the types name.
    object: Path,
    /// The aliases declared so far, each with its number of parameters.
    aliases: Vec<(String, usize)>,
    /// Where no alias is named: in an alias's type.
    plain: bool,
}

impl Generics<'_, '_> {
    /// `t`, or `t` under an empty. A `t` that isn't a type parameter or
    /// an alias has none of its own.
    fn empty(&mut self, t: Type) -> Type {
        let wrap = |t, null| Type::Nullable(Box::new(t), null);
        match self.src.below(4) {
            0 => t,
            1 => wrap(t, false),
            2 => wrap(t, true),
            _ => wrap(wrap(t, false), true),
        }
    }

    fn leaf(&mut self, scope: &[&str]) -> Type {
        match self.src.below(6) {
            0..=2 if !scope.is_empty() => Type::named([*self.src.pick(scope)]),
            2 => Type::Str,
            3 => Type::Scalar(Scalar::U8),
            4 => Type::StrBox,
            _ => Type::Named(TypeRef {
                path: self.object.clone(),
                args: Vec::new(),
            }),
        }
    }

    /// A type over the parameters of `scope`.
    fn ty(&mut self, scope: &[&str], depth: u32) -> Type {
        let d = depth.saturating_sub(1);
        let t = match self.src.below(if depth == 0 { 1 } else { 10 }) {
            0..=2 => self.leaf(scope),
            3 => Type::Array(Box::new(self.ty(scope, d))),
            4 => Type::ArrBox(Box::new(self.ty(scope, d))),
            5 => Type::Tuple(vec![self.ty(scope, d), Type::Scalar(Scalar::U8)]),
            6 => {
                let value = Box::new(self.ty(scope, d));
                let error = if self.src.chance(64) {
                    Path::never()
                } else {
                    Path::err()
                };
                Type::Future(value, error)
            }
            7 => Type::Fn(Box::new(FnType {
                params: (0..self.src.count(2)).map(|_| self.ty(scope, d)).collect(),
                rest: false,
                result: match self.src.below(3) {
                    0 => Type::Unit,
                    _ => self.ty(scope, d),
                },
                throws: None,
            })),
            8 => Type::Named(TypeRef {
                path: Path::new(["Of"]),
                args: vec![self.ty(scope, d)],
            }),
            _ if self.plain || self.aliases.is_empty() => self.leaf(scope),
            _ => {
                let (name, n) = self.src.pick(&self.aliases).clone();
                self.plain = gaps::no_alias_in_args();
                let args = (0..n).map(|_| self.ty(scope, d)).collect();
                self.plain = false;
                Type::Named(TypeRef {
                    path: Path::new([name]),
                    args,
                })
            }
        };
        self.empty(t)
    }

    fn member(&mut self, name: String, scope: &[&str]) -> Member {
        let own = self.src.chance(48);
        let mut scope = scope.to_vec();
        scope.extend(own.then_some(PARAMS[2]));
        let params = (0..self.src.count(2))
            .map(|i| Param {
                name: format!("p{i}"),
                ty: self.ty(&scope, 2),
                once: false,
                unshared: false,
                rest: false,
                span: Span::default(),
            })
            .collect();
        let result = match self.src.below(4) {
            0 => Type::Unit,
            _ => self.ty(&scope, 2),
        };
        Member {
            meta: Meta::default(),
            export: false,
            is_static: false,
            kind: MemberKind::Method(name),
            tparams: scope[scope.len() - usize::from(own)..]
                .iter()
                .map(|p| TypeParam {
                    name: p.to_string(),
                    bound: None,
                    default: None,
                })
                .collect(),
            params,
            result,
            throws: None,
        }
    }

    /// A type argument: a type, an alias of one, or a type over others,
    /// under any empty.
    fn arg(&mut self) -> Type {
        self.ty(&[], 1)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::seed_bytes;

    /// The empties of `t`, as §9 writes them.
    fn empties(t: &Type) -> &'static str {
        match t {
            Type::Nullable(t, true) if matches!(**t, Type::Nullable(_, false)) => "?!",
            Type::Nullable(_, true) => "!",
            Type::Nullable(_, false) => "?",
            _ => "",
        }
    }

    /// §9's table, row by row.
    #[test]
    fn under_is_the_table() {
        let foo = || Type::named(["Foo"]);
        let args = [foo(), under(foo(), false), under(foo(), true)];
        let both = under(under(foo(), false), true);
        let row = |written: &dyn Fn(Type) -> Type| {
            let args = args.iter().chain([&both]);
            args.map(|a| empties(&written(a.clone())))
                .collect::<Vec<_>>()
        };
        assert_eq!(row(&|t| t), ["", "?", "!", "?!"]);
        assert_eq!(row(&|t| under(t, false)), ["?"; 4]);
        assert_eq!(row(&|t| under(t, true)), ["!", "?!", "!", "?!"]);
        assert_eq!(row(&|t| under(under(t, false), true)), ["?!"; 4]);
    }

    /// Every cell of the table comes up: each empty written on a type
    /// parameter, over an argument of each.
    #[test]
    fn generics_cover_the_table() {
        let mut seen = std::collections::BTreeSet::new();
        for seed in 0..2000 {
            let bytes = seed_bytes(seed);
            let (ir, args) = generics(&mut Source::new(&bytes));
            // The types under an empty are visited after it, and aren't
            // written on their own.
            let mut under = 0;
            let mut visit = |t: &Type| {
                if under > 0 {
                    under -= 1;
                    return;
                }
                let mut at = t;
                while let Type::Nullable(inner, _) = at {
                    (at, under) = (inner, under + 1);
                }
                if let Type::Named(r) = at {
                    if let Some(arg) = args.get(&r.path.segments[0]) {
                        seen.insert((empties(t), empties(arg)));
                    }
                }
            };
            for d in &ir.items {
                let Decl::Class(c) = d else { continue };
                for m in &c.members {
                    m.params.iter().for_each(|p| p.ty.walk(&mut visit));
                    m.result.walk(&mut visit);
                }
            }
        }
        assert_eq!(seen.len(), 16, "{seen:?}");
    }
}
