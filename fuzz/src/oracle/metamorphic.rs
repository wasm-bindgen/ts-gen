//! Edits that keep an IR's meaning keep what the stages make of it: each
//! member's key, role and signature. So does reading it as a lib, under
//! an IR that declares its names (§5). Taking out what it states of no
//! ABI (§4) keeps its lowered JSON too, but for what that says of them.

use std::collections::BTreeMap;

use ts_gen_abi::ir::*;
use ts_gen_abi::json::{self, Json};
use ts_gen_abi::key::{Declared, Keyed, Keys};
use ts_gen_abi::layout::Layouts;
use ts_gen_abi::profile::Profile;
use ts_gen_abi::resolve::{Context, Target};
use ts_gen_abi::text::{self, Error};
use ts_gen_abi::validate::{validate, validate_with, Options};

use crate::gen::mutate::{each_meta, Stated};
use crate::gen::{profile, valid};
use crate::oracle::downstream::case;
use crate::{gaps, stage, Failure, Oracle, Source};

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

pub const LIBS: Oracle = Oracle {
    name: "lib-scoped",
    about: "a lib's members have the same keys and signatures under an IR that declares the lib's names",
    check: libs,
    cost: 4,
};

pub const FEATURES: Oracle = Oracle {
    name: "features-inert",
    about: "an IR without its `@feature`s and `@deprecated`s has the same keys and signatures, and the same JSON but for what it says of them",
    check: features,
    cost: 4,
};

pub const SPELLING: Oracle = Oracle {
    name: "spelling-reads-back",
    about: "a type's canonical spelling parses, to a type spelled the same",
    check: spelling,
    cost: 1,
};

type Surface = BTreeMap<String, String>;

fn lines(errors: Vec<Error>) -> String {
    let lines: Vec<String> = errors.iter().map(ToString::to_string).collect();
    lines.join("\n")
}

/// The role and signature of each of `members`, by key.
fn signatures(l: &Layouts<'_>, members: Vec<Keyed<'_>>) -> Surface {
    let mut out = BTreeMap::new();
    for k in members {
        let sig = match l.member(&k, &[]) {
            Ok(s) => format!("{s:?}"),
            Err(e) => format!("no layout: {e}"),
        };
        out.insert(k.key.clone(), format!("{:?} {sig}", k.role));
    }
    out
}

/// Each member's role and signature, by key, and each constant's type
/// and value, by where it's declared: a constant has no key (§6).
fn surface(ir: &Ir, profile: &Profile) -> Result<Surface, String> {
    validate(ir).map_err(lines)?;
    let l = Layouts::new(ir, profile);
    let keys = Keys::new(ir);
    let mut out = signatures(&l, keys.members());
    for d in keys.declared() {
        if let Declared::Const(c) = d {
            let owner = c.owner.map(|o| o.name());
            let at = (c.cx.module, &c.cx.namespace, owner, c.name);
            out.insert(
                format!("const {at:?}"),
                format!("{:?} = {:?}", c.ty, c.value),
            );
        }
    }
    Ok(out)
}

/// A signature without the lib each path of a back edge is pinned to
/// (`Base::Lib`), which it is where the IR declares the path too: the
/// path as the lib alone bases it.
fn unpinned(sig: &str) -> String {
    const PIN: &str = "base: Lib(";
    let mut out = String::new();
    let mut rest = sig;
    while let Some(at) = rest.find(PIN) {
        out.push_str(&rest[..at]);
        let pin = &rest[at + PIN.len()..];
        let module = pin.trim_start_matches(|c: char| c.is_ascii_digit());
        rest = match module.strip_prefix(", None)") {
            Some(after) => {
                out.push_str("base: Root");
                after
            }
            None => {
                // `, Some("spec"))`: the specifier ends at its quote.
                let spec = &module[", Some(".len()..];
                let mut escaped = false;
                let end = spec[1..].find(|c: char| {
                    let ends = c == '"' && !escaped;
                    escaped = c == '\\' && !escaped;
                    ends
                });
                let end = end.map_or(spec.len(), |e| e + 2);
                out.push_str("base: Module(");
                out.push_str(&spec[..end]);
                &spec[end + 1..]
            }
        };
    }
    out + rest
}

/// [`surface`] of `lib`'s members, read under `ir`, which is `with` it.
fn lib_surface(ir: &Ir, lib: &Ir, profile: &Profile) -> Result<Surface, String> {
    let libs = std::slice::from_ref(lib);
    let opts = Options {
        libs,
        ..Options::default()
    };
    validate_with(ir, opts).map_err(lines)?;
    let l = Layouts::with_libs(ir, &[lib], profile);
    let mut members = signatures(&l, Keys::with_libs(ir, &[lib]).lib_members());
    members.values_mut().for_each(|sig| *sig = unpinned(sig));
    Ok(members)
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
    agree(&before, &after, fail)
}

/// `after` has `before`'s keys, each with its signature.
fn agree(
    before: &Surface,
    after: &Surface,
    fail: impl Fn(String) -> Failure,
) -> Result<(), Failure> {
    for (key, sig) in before {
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
                for parent in c.extends.iter_mut().chain(&mut c.implements) {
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
            Decl::Struct(s) => s.fields.iter_mut().for_each(|field| f(&mut field.ty, &[])),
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
pub(crate) fn under(t: Type, null: bool) -> Type {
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
pub(crate) fn written_out(t: &Type, aliases: &BTreeMap<String, Alias>, scope: &[String]) -> Type {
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

/// A declaration of another kind where each of `items`' types is declared:
/// an enum for a class, an interface for an enum, an alias or a struct. A namespace
/// or module is one of those among its own.
fn shadows(items: &[Decl], class: &Class, enum_: &Enum) -> Vec<Decl> {
    let shadow = |d: &Decl| match d {
        Decl::Member(_) => None,
        Decl::Class(c) => Some(Decl::Enum(Enum {
            name: c.name.clone(),
            ..enum_.clone()
        })),
        Decl::Enum(Enum { name, .. })
        | Decl::Alias(Alias { name, .. })
        | Decl::Struct(Struct { name, .. }) => Some(Decl::Class(Class {
            name: name.clone(),
            ..class.clone()
        })),
        Decl::Namespace(n) => {
            let items = shadows(&n.items, class, enum_);
            (!items.is_empty()).then(|| {
                Decl::Namespace(Namespace {
                    meta: Meta::default(),
                    items,
                    ..n.clone()
                })
            })
        }
        Decl::Module(m) => {
            let items = shadows(&m.items, class, enum_);
            (!items.is_empty()).then(|| {
                Decl::Module(Module {
                    meta: Meta::default(),
                    items,
                    exports: None,
                    ..m.clone()
                })
            })
        }
    };
    items.iter().filter_map(shadow).collect()
}

/// A lib's paths name the lib's declarations (§5): its members are the
/// same under an IR that declares none of its names and one that declares
/// each of them.
fn libs(src: &mut Source) -> Result<(), Failure> {
    let mut lib = valid::ir(src);
    let profile = profile::profile(src);
    lib.lib = Some("fuzzed".into());
    let other = text::parse("ir 1;\ninterface C {}\nenum E { @js(\"e\") A; }\n").unwrap();
    let [Decl::Class(class), Decl::Enum(enum_)] = &other.items[..] else {
        unreachable!()
    };
    let over = |items| Ir {
        lib: None,
        with: vec!["fuzzed".into()],
        items,
    };
    let plain = over(Vec::new());
    let shadowing = over(shadows(&lib.items, class, enum_));
    let input = format!(
        "{}\n// under:\n{}",
        text::print(&lib),
        text::print(&shadowing)
    );
    stage(&input);
    let fail = |m: String| {
        Failure::new(
            format!("under an IR that declares its names, the lib differs\n{m}"),
            &input,
        )
    };
    let before = lib_surface(&plain, &lib, &profile)
        .map_err(|e| fail(format!("the lib was invalid\n{e}")))?;
    let after = lib_surface(&shadowing, &lib, &profile)
        .map_err(|e| fail(format!("the IR is invalid\n{e}")))?;
    agree(&before, &after, fail)
}

/// `json` without the features and the deprecations it says, and how
/// many of each it said.
fn unsaid(json: &Json, said: &mut [usize; 2]) -> Json {
    match json {
        Json::Arr(xs) => Json::Arr(xs.iter().map(|x| unsaid(x, said)).collect()),
        Json::Obj(fields) => {
            let kept = fields.iter().filter_map(|(k, v)| {
                let at = ["features", "deprecated"].iter().position(|a| a == k);
                match at {
                    Some(at) => {
                        said[at] += 1;
                        None
                    }
                    None => Some((k.clone(), unsaid(v, said))),
                }
            });
            Json::Obj(kept.collect())
        }
        other => other.clone(),
    }
}

/// The properties of each `type interface` of `items`.
fn properties<'a>(items: &'a [Decl], out: &mut Vec<&'a Member>) {
    for d in items {
        match d {
            Decl::Namespace(n) => properties(&n.items, out),
            Decl::Module(m) => properties(&m.items, out),
            Decl::Class(c) if c.type_level => out.extend(&c.members),
            _ => {}
        }
    }
}

/// `@feature` and `@deprecated` state no ABI (§4): the IR without them
/// has each member's key, role and signature, and lowers to the same
/// JSON, which says each where the IR states it and nowhere else.
fn features(src: &mut Source) -> Result<(), Failure> {
    let ir = valid::ir(src);
    let profile = profile::profile(src);
    let input = case(&ir, &profile);
    stage(&input);
    let (mut edited, mut stated) = (ir.clone(), [0; 2]);
    let mut states = |meta: &Meta| {
        stated[0] += usize::from(!meta.attrs.feature.is_empty());
        stated[1] += usize::from(meta.attrs.deprecated.is_some());
    };
    each_meta(&mut edited, &mut |meta, on| {
        if on != Stated::Member {
            states(meta);
        }
        (meta.attrs.feature, meta.attrs.deprecated) = (Vec::new(), None);
    });
    // The JSON has the members with a JS value, a call's key or a
    // constant: not a static or a constructor of what a module doesn't
    // export (§5). A `type interface`'s are its properties (§4).
    for declared in Keys::new(&ir).declared() {
        match declared {
            Declared::Call(k) => states(&k.member.meta),
            Declared::Const(c) => states(&c.member.meta),
        }
    }
    let mut props = Vec::new();
    properties(&ir.items, &mut props);
    props.iter().for_each(|m| states(&m.meta));
    let what = "without its features and deprecations";
    same(&ir, &edited, &profile, what)?;
    let fail = |m: String| Failure::new(format!("{what}, the JSON differs\n{m}"), &input);
    let mut said = [0; 2];
    let with = unsaid(&json::lower(&ir, &profile), &mut said);
    let without = json::lower(&edited, &profile);
    if with != without {
        let (with, without) = (with.pretty(), without.pretty());
        let (was, is) = difference(&with, &without);
        return Err(fail(format!("it was\n{was}\nand is\n{is}")));
    }
    if said != stated {
        return Err(fail(format!(
            "the IR states {} features and {} deprecations, and the JSON says {} and {}",
            stated[0], stated[1], said[0], said[1]
        )));
    }
    Ok(())
}

fn spelling(src: &mut Source) -> Result<(), Failure> {
    let ir = valid::ir(src);
    let printed = text::print(&ir);
    stage(&printed);
    let keys = Keys::new(&ir);
    for k in keys.members() {
        let m = k.member;
        for t in m.params.iter().map(|p| &p.ty).chain([&m.result]) {
            if gaps::respelled(&keys, &k.cx, t) {
                continue;
            }
            // An operation names a type by its erasure (§13), which is
            // what a name read at the root has to give back.
            let param = |r: &TypeRef| {
                matches!(
                    keys.symbols.resolve(&r.path, &k.cx),
                    Some(Target::TypeParam)
                )
            };
            let erased = t.map_named(&|r| param(r).then_some(Type::Any));
            let spelled = keys.ty(&erased, &k.cx);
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
