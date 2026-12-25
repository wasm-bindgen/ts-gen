//! The arms of an enum: those a parameter of it binds one by one, the
//! variants its Rust enum tells apart, and the type arms share.
//!
//! A read tells an enum's arms apart at runtime, so its Rust enum has a
//! variant for each arm a read can tell: a literal as a unit variant, any
//! other type as a tuple variant of its return lowering, shapes last and
//! several as the one `Object`.

use std::collections::{HashMap, HashSet};

use proc_macro2::{TokenStream, TokenTree};
use quote::quote;
use ts_gen_abi::enums::FlatArm;
use ts_gen_abi::instance::{self, Alt, Head};
use ts_gen_abi::ir::{
    Base, Bound, ClassKind, Decl, Holds, Ir, JsEntries, Literal, Path, PropKind, Scalar, Type,
    TypeParam, TypeRef,
};
use ts_gen_abi::naming as shared;
use ts_gen_abi::resolve::{Context, Location, Symbols, TypeDecl};
use ts_gen_abi::text::print_type;

use crate::names::{ident, At};
use crate::naming::{rustify, Kind};
use crate::overloads::{Arm, Given};
use crate::types::{Pos, Unbound};
use crate::Gen;

/// The enums the output declares for no declaration of the IR's: a
/// `buffer`'s two classes, where one is read, and each enum of a lib
/// that no crate declares, where one is named.
#[derive(Clone, Default)]
pub(crate) struct Table {
    /// The type names taken at the top level.
    taken: HashSet<String>,
    /// Its name and its item at the end of the output, once it is read.
    buffer: Option<(String, TokenStream)>,
    /// Each lib enum named, with its lib and its name at the top level.
    pub(crate) libs: Vec<(Location, usize, String)>,
}

/// One variant of an enum.
pub(crate) struct Variant {
    pub name: String,
    /// The arm: a literal, or the type its payload holds.
    pub ty: Type,
    pub payload: Option<TokenStream>,
    /// The test of its own the arm is told by ([`Gen::arm_test`]).
    pub test: Option<TokenStream>,
}

/// An arm of an enum as its variant is declared from: its type, and the
/// test of its own it is told by.
pub(crate) type Tested = (Type, Option<TokenStream>);

/// A variant before it is named: its arm, its payload and its test.
type Kept = (Type, Option<TokenStream>, Option<TokenStream>);

/// The variants the arms of an enum make.
pub(crate) struct Arms {
    pub variants: Vec<Variant>,
    pub fallback: bool,
    /// The shapes that share its `Object` arm, as the IR spells each.
    pub merged: Vec<String>,
    /// The Rust type of each of those shapes.
    pub shapes: Vec<TokenStream>,
    /// Each payload whose arms don't all have the test one of them has,
    /// as the IR spells it.
    pub untold: Vec<String>,
}

impl Table {
    /// Whether a type the output declares is named `name`.
    pub(crate) fn declares(&self, name: &str) -> bool {
        self.taken.contains(name)
    }

    /// `name`, numbered where it is taken.
    fn declare(&mut self, name: &str) -> String {
        let mut out = name.to_string();
        let mut n = 2;
        while !self.taken.insert(out.clone()) {
            out = format!("{name}{n}");
            n += 1;
        }
        out
    }
}

/// The global `name`, from any context.
fn global(name: &str) -> Type {
    Type::Named(TypeRef {
        path: Path::rooted([name]),
        args: Vec::new(),
    })
}

/// `t` under the empties it admits: `undefined`, `null` or both.
pub(crate) fn under_empties(mut t: Type, undefined: bool, null: bool) -> Type {
    for (admits, null) in [(undefined, false), (null, true)] {
        if admits {
            t = Type::Nullable(Box::new(t), null);
        }
    }
    t
}

/// `name` as the identifier a test names a property by, where it is
/// one in Rust too.
fn js_ident(name: &str) -> Option<proc_macro2::Ident> {
    let mut chars = name.chars();
    let first = chars.next()?;
    let plain = (first.is_ascii_alphabetic() || first == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
        && name != "_";
    plain.then(|| proc_macro2::Ident::new(name, proc_macro2::Span::call_site()))
}

/// The literal a test in JS holds a property `===` to.
fn test_literal(l: &Literal) -> TokenStream {
    let signed = |negative: bool, n: proc_macro2::Literal| match negative {
        true => quote! { -#n },
        false => quote! { #n },
    };
    match l {
        Literal::Str(s) => quote! { #s },
        Literal::Int(n) => signed(
            *n < 0,
            proc_macro2::Literal::u64_unsuffixed(n.unsigned_abs()),
        ),
        Literal::Float(n) => signed(
            n.0.is_sign_negative(),
            proc_macro2::Literal::f64_unsuffixed(n.0.abs()),
        ),
        Literal::Bool(b) => quote! { #b },
        Literal::Null => quote! { null },
    }
}

/// One alternative of a test as `is_type_of` takes it, an object type:
/// of a class, where it has one, and with each property once, as the
/// members its type is a union of.
#[derive(Clone, Debug, PartialEq)]
struct Object {
    class: Option<Head>,
    props: Vec<(String, Vec<Member>)>,
}

/// One member of a property's type.
#[derive(Clone, Debug, PartialEq)]
enum Member {
    /// `any`: the property is there, whatever it holds.
    Any,
    /// A literal the property is `===`.
    Lit(Literal),
    /// A type `typeof` tells, by its word.
    Word(&'static str),
    /// `any[]`: an array, of any element.
    Array,
    /// A class the property is an instance of.
    Class(Head),
}

/// The alternative `alt` as an object type, which names a property
/// once: one tested twice is tested by the narrower of the two, as a
/// literal is of its kind. `Ok(None)` for an alternative no value
/// passes: of an interface with no test, which no value is an instance
/// of, or with a property asked to be two things. `Err` with a property
/// asked for two things that no one type is, such as two classes.
fn object(symbols: &Symbols<'_>, alt: &Alt) -> Result<Option<Object>, String> {
    if matches!(alt.head, Some(Head::Interface(_))) {
        return Ok(None);
    }
    let passes = |x: &Holds<Head>, y: &Holds<Head>| {
        let alone = |holds: &Holds<Head>| Alt {
            head: None,
            props: vec![(String::new(), holds.clone())],
        };
        instance::implies(symbols, &[alone(x)], &[alone(y)])
    };
    let mut asked: Vec<(&String, Vec<&Holds<Head>>)> = Vec::new();
    for (name, holds) in &alt.props {
        let at = asked.iter().position(|(n, _)| *n == name);
        let at = at.unwrap_or_else(|| {
            asked.push((name, Vec::new()));
            asked.len() - 1
        });
        let of = &mut asked[at].1;
        if of.iter().any(|h| instance::excludes(symbols, h, holds)) {
            return Ok(None);
        }
        if !of.iter().any(|h| passes(h, holds)) {
            of.retain(|h| !passes(holds, h));
            of.push(holds);
        }
    }
    let mut props = Vec::new();
    for (name, of) in asked {
        let [holds] = of.as_slice() else {
            return Err(name.clone());
        };
        let member = match holds {
            Holds::There => Member::Any,
            Holds::Lit(is) => Member::Lit(is.clone()),
            Holds::Kind(PropKind::Str) => Member::Word("string"),
            Holds::Kind(PropKind::Number) => Member::Word("number"),
            Holds::Kind(PropKind::Bool) => Member::Word("boolean"),
            Holds::Kind(PropKind::BigInt) => Member::Word("bigint"),
            Holds::Kind(PropKind::Array) => Member::Array,
            Holds::Kind(PropKind::Class(of)) => Member::Class(of.clone()),
        };
        props.push((name.clone(), vec![member]));
    }
    Ok(Some(Object {
        class: alt.head.clone(),
        props,
    }))
}

/// `alt` with each integer as the number JS reads it as, the nearest
/// double: two integers past 2^53 that are one number there are one
/// literal, which a property can be asked to be twice.
fn as_js(alt: &Alt) -> Alt {
    let read = |(name, holds): &(String, Holds<Head>)| {
        let holds = match holds {
            Holds::Lit(Literal::Int(n)) => Holds::Lit(Literal::Int(*n as f64 as i64)),
            holds => holds.clone(),
        };
        (name.clone(), holds)
    };
    Alt {
        head: alt.head.clone(),
        props: alt.props.iter().map(read).collect(),
    }
}

/// Where `a` and `b` differ in the literals of one property alone: of
/// one class, with the same properties in the same order, each of the
/// same type but that one, which is a literal or a union of them in
/// both. A union is the same type in any order of its members.
fn differ_in_a_literal(a: &Object, b: &Object) -> Option<usize> {
    let literals = |members: &[Member]| members.iter().all(|m| matches!(m, Member::Lit(_)));
    let named_alike = a
        .props
        .iter()
        .map(|p| &p.0)
        .eq(b.props.iter().map(|p| &p.0));
    if a.class != b.class || !named_alike {
        return None;
    }
    let differs = |&i: &usize| {
        let (a, b) = (&a.props[i].1, &b.props[i].1);
        a.len() != b.len() || a.iter().any(|m| !b.contains(m))
    };
    let mut differing = (0..a.props.len()).filter(differs);
    let at = differing.next()?;
    let one = differing.next().is_none();
    (one && literals(&a.props[at].1) && literals(&b.props[at].1)).then_some(at)
}

/// `objects` with each two that differ in the literals of one property
/// alone as one, in the place of the first, whose property is the union
/// of both's literals in the order they are first written: `{ role:
/// "user" } | { role: "system" }` is `{ role: "user" | "system" }`. It
/// is done until no two do, so the objects take what they took.
fn merged(mut objects: Vec<Object>) -> Vec<Object> {
    loop {
        let pair = (0..objects.len()).find_map(|i| {
            let later = i + 1..objects.len();
            let mut found =
                later.filter_map(|j| Some((j, differ_in_a_literal(&objects[i], &objects[j])?)));
            found.next().map(|(j, at)| (i, j, at))
        });
        let Some((i, j, at)) = pair else {
            return objects;
        };
        let mut later = objects.remove(j);
        let union = &mut objects[i].props[at].1;
        for literal in later.props.swap_remove(at).1 {
            if !union.contains(&literal) {
                union.push(literal);
            }
        }
    }
}

/// `objects` as `is_type_of` takes a test: the object types joined by
/// `|`, each of a class as `Class & { … }`, the class by the Rust path
/// `class` gives it. `None` where it gives a class none.
fn spelled(
    objects: &[Object],
    class: &dyn Fn(&Head) -> Option<TokenStream>,
) -> Option<TokenStream> {
    let lone = objects.len() == 1;
    let mut alternatives = Vec::new();
    for o in objects {
        let mut props = Vec::new();
        for (name, members) in &o.props {
            let name = match js_ident(name) {
                Some(id) => quote! { #id },
                None => quote! { #name },
            };
            // A name alone is a property that is there.
            if members == &[Member::Any] {
                props.push(name);
                continue;
            }
            let mut types = Vec::new();
            for m in members {
                types.push(match m {
                    Member::Any => quote! { any },
                    Member::Lit(is) => test_literal(is),
                    Member::Word(word) => {
                        let word = proc_macro2::Ident::new(word, proc_macro2::Span::call_site());
                        quote! { #word }
                    }
                    Member::Array => quote! { any[] },
                    Member::Class(of) => class(of)?,
                });
            }
            props.push(quote! { #name: #(#types)|* });
        }
        let head = match &o.class {
            Some(head) => Some(class(head)?),
            None => None,
        };
        // A path alone is a Rust function to `is_type_of`.
        alternatives.push(match head {
            Some(c) if o.props.is_empty() && !lone => c,
            Some(c) => quote! { #c & { #(#props),* } },
            None => quote! { { #(#props),* } },
        });
    }
    Some(quote! { #(#alternatives)|* })
}

/// `t` with each path as its names alone: what a warning spells,
/// however the type was reached.
fn by_name(t: &Type) -> Type {
    t.map_named(&|r| {
        let path = Path::new(r.path.segments.iter().cloned());
        let args = r.args.iter().map(by_name).collect();
        Some(Type::Named(TypeRef { path, args }))
    })
}

impl<'a> Gen<'a> {
    /// The arms of a parameter of type `t`: one per arm of its
    /// enum, as [`Gen::arm_union`] gives them, and the one any other
    /// type is. A string literal is a constant the binding passes. An arm
    /// that is an enum with a value arm is itself, beside an arm per arm
    /// of it, one level down: before them, as a held enum is.
    pub(crate) fn union_arms(
        &self,
        t: &Type,
        cx: &Context<'_>,
        at: &At<'_>,
    ) -> Result<Vec<Arm>, Unbound> {
        self.arms_of_union(t, true, cx, at)
    }

    fn arms_of_union(
        &self,
        t: &Type,
        nests: bool,
        cx: &Context<'_>,
        at: &At<'_>,
    ) -> Result<Vec<Arm>, Unbound> {
        let given = match t {
            Type::Union(arms) => arms.clone(),
            t => {
                let (bare, ..) = self.symbols.empties(t, cx);
                vec![self.symbols.absolute(&bare, cx, &HashMap::new())]
            }
        };
        let mut arms: Vec<Arm> = Vec::new();
        for ty in normal(given) {
            if let Some(buffer) = self.buffer_arms(&ty, cx, at) {
                arms.extend(buffer?);
                continue;
            }
            let nested = self
                .arm_union(&ty, cx)
                .filter(|_| nests && self.valued(&ty, cx));
            if let Some(nested) = nested {
                let whole = self.arm(&ty, self.ty(&ty, cx, at, Pos::Arg)?, cx);
                let each = self.arms_of_union(&nested, false, cx, at)?;
                arms.extend([whole].into_iter().chain(each));
                continue;
            }
            let arm = match &ty {
                Type::Lit(l) => Arm {
                    ty: ty.clone(),
                    word: String::new(),
                    given: Given::Const(l.clone()),
                    literal: true,
                    held: false,
                },
                _ => self.arm(&ty, self.ty(&ty, cx, at, Pos::Arg)?, cx),
            };
            arms.push(arm);
        }
        Ok(arms)
    }

    /// Whether `t` is a shape: an interface the output declares that has
    /// no runtime class and states no test of its own
    /// ([`Gen::type_test`]), so any object is one.
    pub(crate) fn is_shape(&self, t: &Type, cx: &Context<'_>) -> bool {
        self.declared_interface(t, cx)
            .is_some_and(|loc| !matches!(self.tested(&loc), Some((_, Ok(_)))))
    }

    /// Where the interface `t` names in `cx` is, for one the output
    /// declares.
    fn declared_interface(&self, t: &Type, cx: &Context<'_>) -> Option<Location> {
        let Type::Named(r) = t else { return None };
        let lib = self.symbols.lib_of(&r.path, cx).is_some();
        match self.symbols.resolve_decl(&r.path, cx)? {
            (loc, TypeDecl::Class(c)) => {
                let declared =
                    c.kind == ClassKind::Interface && !lib && !self.stands_for_external(c, &loc);
                declared.then_some(loc)
            }
            _ => None,
        }
    }

    /// The `instance` of the class or interface at `loc`, as the IR
    /// spells it and as the object types its `is_type_of` states, or
    /// why it isn't stated ([`Gen::stated`]): `None` when it has none.
    fn tested(&self, loc: &Location) -> Option<(String, Result<Vec<Object>, String>)> {
        let alts = instance::of_type(&self.symbols, &loc.absolute(), &Context::default())?;
        Some((instance::spell(&alts), self.stated(&alts)))
    }

    /// The `instance` of the class or interface at `loc` as `is_type_of`
    /// takes a test in JS, a type written at `at`: object types joined
    /// by `|`, each of a class, with properties, or both, and a function
    /// that is false for a test no value passes, which is warned of.
    /// `None` when it has no `instance`, or one that isn't stated
    /// ([`Gen::stated`]), which is warned of: the type is then tested as
    /// its kind is.
    pub(crate) fn type_test(&self, loc: &Location, at: &At<'_>) -> Option<TokenStream> {
        let (test, stated) = self.tested(loc)?;
        let name = ts_gen_abi::key::location(loc);
        match stated {
            Ok(objects) => {
                if objects.is_empty() {
                    self.warn(format!(
                        "`{name}`: no value is one, as its test `{test}` passes no value"
                    ));
                }
                self.spelled(&objects, at)
            }
            Err(why) => {
                let decl = self
                    .symbols
                    .resolve_decl(&loc.absolute(), &Context::default());
                let read = match decl {
                    Some((_, TypeDecl::Class(c))) if c.kind == ClassKind::Class => {
                        "any instance of its class is one"
                    }
                    _ => "any object is one",
                };
                self.warn(format!(
                    "`{name}`: {read}, as its test `{test}` isn't stated, {why}"
                ));
                None
            }
        }
    }

    /// The test of its own the arm `a` of an enum is told by, as the
    /// `is_type_of` of its variant, written at `at`, which is read
    /// unchecked as the arm's type once the test passes: `None` for an
    /// arm with none, one that holds no class or interface, and a test
    /// that isn't stated ([`Gen::stated`]).
    ///
    /// A test that isn't stated is warned of: the arm is then read by
    /// its type's test, which may take what the IR's test leaves to a
    /// later arm. So is a test no value passes, a function that is
    /// false, with which the variant is never read.
    pub(crate) fn arm_test(&self, a: &FlatArm<'_>, at: &At<'_>) -> Option<TokenStream> {
        let test = a.arm.meta.attrs.js.instance()?;
        let cx = a.context();
        let alts = instance::alts(&self.symbols, test, &cx)?;
        let class = |t: &Type| match self.symbols.head(t, &cx) {
            Type::Named(r) => matches!(
                self.symbols.resolve_decl(&r.path, &cx),
                Some((_, TypeDecl::Class(_)))
            ),
            _ => false,
        };
        let stated = match a.arm.payload.as_slice() {
            [t] if class(t) => self.stated(&alts),
            _ => Err("as it holds no class or interface".into()),
        };
        let (owner, arm, test) = (&a.owner, &a.arm.name, instance::spell(&alts));
        match stated {
            Ok(objects) => {
                if objects.is_empty() {
                    self.warn(format!(
                        "`{owner}`: its arm `{arm}` is never read, as its test `{test}` passes no value"
                    ));
                }
                self.spelled(&objects, at)
            }
            Err(why) => {
                self.warn(format!(
                    "`{owner}`: its arm `{arm}` is read by its type's test, not by `{test}`, {why}"
                ));
                None
            }
        }
    }

    /// `alts` as the object types an `is_type_of` states, none where no
    /// value passes any of them, or why it states none: a class that
    /// has no type in Rust can't be named, and a property tested two
    /// ways that no one type is can't be written.
    fn stated(&self, alts: &[Alt]) -> Result<Vec<Object>, String> {
        let mut objects = Vec::new();
        for alt in alts {
            let object = object(&self.symbols, &as_js(alt))
                .map_err(|name| format!("which tests `{name}` in two ways that are no one type"))?;
            // Two alternatives may be one once their numbers are JS's.
            objects.extend(object.filter(|o| !objects.contains(o)));
        }
        let typed = |head: &Head| self.asked(|| self.class_path(head, &At::default()).is_some());
        let named = |o: &Object| {
            let kinds = o.props.iter().flat_map(|(_, members)| members);
            let kinds = kinds.filter_map(|m| match m {
                Member::Class(of) => Some(of),
                _ => None,
            });
            o.class.iter().chain(kinds).all(typed)
        };
        match objects.iter().all(named) {
            true => Ok(merged(objects)),
            false => Err("which names a class that has no type in Rust".into()),
        }
    }

    /// `objects` as `is_type_of` takes a test written at `at`, each
    /// class by the path of its Rust type there, which as a type's name
    /// is cased is no word of TypeScript's. With no object, which no
    /// type of TypeScript's it takes says, it is the Rust function that
    /// is false of every value.
    fn spelled(&self, objects: &[Object], at: &At<'_>) -> Option<TokenStream> {
        if objects.is_empty() {
            return Some(quote! { |_| false });
        }
        spelled(objects, &|head| self.class_path(head, at))
    }

    /// The Rust type of the class `head`, as `at` names it: what a test
    /// names a class by, for `instanceof` the class that type imports.
    /// Another crate's is named in full, as a type of the output may
    /// have its name where the test is written. `None` for a class with
    /// none: one the output doesn't declare, as no root holds it, and
    /// one of a lib, a global or a value of a module the IR doesn't
    /// declare that no other crate is known to.
    fn class_path(&self, head: &Head, at: &At<'_>) -> Option<TokenStream> {
        match head {
            Head::Class(loc, lib) => {
                let cx = Context {
                    lib: *lib,
                    ..Context::default()
                };
                let (_, decl) = self.symbols.resolve_decl(&loc.absolute(), &cx)?;
                let TypeDecl::Class(c) = decl else {
                    return None;
                };
                let mapped = |m: &String| self.externalised.contains(m);
                let foreign = lib.is_some()
                    || loc.module.as_ref().is_some_and(mapped)
                    || self.stands_for_external(c, loc);
                if foreign {
                    return self.external_path(loc, at);
                }
                self.surface.ty(loc)?;
                self.type_path(loc, decl, *lib, &Context::default(), at)
                    .ok()
            }
            Head::Global(path) => match &path.base {
                // What a module exports is no global of its name: it is
                // the type a mapping of the module has for it.
                Base::Module(spec) | Base::Lib(_, Some(spec)) => {
                    let (name, ns) = path.segments.split_last()?;
                    let mods = ns.iter().map(|ns| rustify(Kind::Value, ns) + "::");
                    let rust: String = mods.chain([rustify(Kind::Type, name)]).collect();
                    let mapped = self.externals.resolve_in_module(&rust, spec)?;
                    Some(self.root_relative(mapped.path.parse().ok()?, at))
                }
                _ => self.external_path(
                    &Location {
                        module: None,
                        path: path.segments.clone(),
                    },
                    at,
                ),
            },
            Head::Interface(_) => None,
        }
    }

    /// The variants the arms `arms` of an enum make, each payload as
    /// `at` names it.
    ///
    /// Arms of one payload are one variant, which is told by a test of
    /// its own where each of them is told by that test: a variant reads
    /// what passes its test alone, so the test of one arm would lose the
    /// values of another.
    pub(crate) fn declared_arms(&self, arms: &[Tested], at: &At<'_>) -> Result<Arms, Unbound> {
        let cx = Context::default();
        let mut kept: Vec<Kept> = Vec::new();
        let mut shapes: Vec<Kept> = Vec::new();
        let mut payloads: Vec<String> = Vec::new();
        let mut catch_all = false;
        // A `buffer` is one of two classes.
        let classes = |(a, test): &Tested| match a {
            Type::Buffer => vec![
                (global("ArrayBuffer"), None),
                (global("ArrayBufferView"), None),
            ],
            a => vec![(a.clone(), test.clone())],
        };
        // Each arm, its payload and that as text, and its test.
        let mut read: Vec<(Type, Option<TokenStream>, String, Option<TokenStream>)> = Vec::new();
        for (a, test) in arms.iter().flat_map(classes) {
            let payload = match a {
                Type::Lit(_) => None,
                _ => Some(self.ty(&a, &cx, at, Pos::Ret)?),
            };
            let text = payload.as_ref().map(|p| p.to_string()).unwrap_or_default();
            read.push((a, payload, text, test));
        }
        let told = |payload: &str| -> Option<TokenStream> {
            let mut tests = read
                .iter()
                .filter(|(_, _, text, _)| text == payload)
                .map(|(.., test)| test.as_ref());
            let first = tests.next()??;
            let same =
                |t: Option<&TokenStream>| t.is_some_and(|t| t.to_string() == first.to_string());
            tests.all(same).then(|| first.clone())
        };
        let mut untold: Vec<String> = Vec::new();
        let mut viewed = false;
        let mut iterables: Vec<Kept> = Vec::new();
        for (a, payload, text, own) in &read {
            let Some(payload) = payload else {
                kept.push((a.clone(), None, None));
                continue;
            };
            // An iterable no binding states is told by its iterator, after
            // every other arm but the shapes: a list or an iterable class is
            // its own arm's, and a record after it would take a list of pairs.
            if let Some(kind) = iterable(a, &|p| self.symbols.lib_of(p, &cx).is_some()) {
                let test = iterable_test(kind);
                if !iterables
                    .iter()
                    .any(|(_, _, t)| t.as_ref().map(|t| t.to_string()) == Some(test.to_string()))
                {
                    iterables.push((a.clone(), Some(payload.clone()), Some(test)));
                }
                continue;
            }
            let test = told(text);
            let spelled = print_type(&by_name(a));
            if own.is_some() && test.is_none() && !untold.contains(&spelled) {
                untold.push(spelled);
            }
            let arm = (a.clone(), Some(payload.clone()), test.clone());
            if self.is_unresolved(payload) {
                catch_all = true;
            } else if payloads.contains(text) {
                continue;
            } else if test.is_none()
                && (text == "Object" || text.starts_with("Object <") || self.is_shape(a, &cx))
            {
                payloads.push(text.clone());
                shapes.push(arm);
            } else {
                payloads.push(text.clone());
                kept.push(arm);
            }
            // A view other than a `Uint8Array` is the `Object` of any view,
            // after it, where it would fail the read, or be another arm's.
            if self.is_view(a, &cx) && !viewed {
                viewed = true;
                let test = quote! { ::js_sys::ArrayBuffer::is_view };
                kept.push((a.clone(), Some(quote! { ::js_sys::Object }), Some(test)));
            }
        }
        // Shapes can't be told apart, so several are the one `Object`.
        let merged = shapes.len() > 1;
        let spelled_shape = |(a, ..): &Kept| print_type(&by_name(a));
        let sharing: Vec<String> = match merged {
            true => shapes.iter().map(spelled_shape).collect(),
            false => Vec::new(),
        };
        let sharing_types: Vec<TokenStream> = match merged {
            true => shapes.iter().filter_map(|(_, p, _)| p.clone()).collect(),
            false => Vec::new(),
        };
        let shape = match merged {
            true => Some((global("Object"), Some(quote! { Object }), None)),
            false => shapes.pop(),
        };
        let fallback = shape.is_some() && !catch_all;
        kept.extend(iterables);
        kept.extend(shape);
        if catch_all {
            kept.push((Type::Any, Some(quote! { JsValue }), None));
        }
        Ok(Arms {
            variants: variants(kept, &|e| self.ty(e, &cx, at, Pos::Elem).ok()),
            fallback,
            merged: sharing,
            shapes: sharing_types,
            untold,
        })
    }

    /// The item of the enum `arms` under the name `id`.
    pub(crate) fn enum_item(
        &self,
        id: &syn::Ident,
        arms: &Arms,
        doc: &Option<String>,
    ) -> TokenStream {
        let variants = arms.variants.iter().map(|v| {
            let name = ident(&v.name);
            match (&v.ty, &v.payload) {
                (_, Some(payload)) => match &v.test {
                    Some(test) => quote! { #[wasm_bindgen(is_type_of = #test)] #name(#payload) },
                    None => quote! { #name(#payload) },
                },
                (Type::Lit(l), _) => match crate::enums::literal_value(l) {
                    Some(value) => quote! { #name = #value },
                    None => quote! { #name },
                },
                _ => quote! { #name },
            }
        });
        let mut attrs = vec![quote! { private }];
        attrs.extend(arms.fallback.then(|| quote! { fallback }));
        let doc = crate::callables::doc(doc);
        quote! {
            #doc
            #[wasm_bindgen(#(#attrs),*)]
            #[derive(Clone, Debug)]
            pub enum #id {
                #(#variants),*
            }
        }
    }

    /// Says that the shapes of `arms`, the variants of the enum `name`,
    /// share its `Object` arm, and that arms of one payload aren't told
    /// by the test one of them has.
    pub(crate) fn warn_merged(&self, name: &str, arms: &Arms) {
        if !arms.merged.is_empty() {
            self.warn(format!(
                "`{}` in one enum can't be told apart at runtime; they share one `Object` arm of `{name}`",
                arms.merged.join("`, `"),
            ));
        }
        for payload in &arms.untold {
            self.warn(format!(
                "`{name}`: its arms of `{payload}` are one variant, read by its type's test, as they don't all have the one test"
            ));
        }
    }

    /// Takes the name of each type the output declares among `items` and
    /// the containers inside them, which the enum of a `buffer` isn't
    /// named.
    pub(crate) fn take_names(&self, items: &'a [Decl], at: &At<'a>) {
        for d in items {
            match d {
                Decl::Class(_) | Decl::Enum(_) | Decl::Alias(_) => {
                    let loc = at.loc(d.name().unwrap_or_default());
                    if self.declares(d, &loc) {
                        let name = self.type_ident(&loc).to_string();
                        self.unions.borrow_mut().taken.insert(name);
                    }
                }
                Decl::Namespace(n) => self.take_names(&n.items, &at.inside(&n.name)),
                Decl::Module(m) => {
                    let inner = At {
                        module: Some(&m.spec),
                        ns: Vec::new(),
                    };
                    self.take_names(&m.items, &inner)
                }
                Decl::Member(_) => {}
            }
        }
    }

    /// The enum of the two classes a `buffer` is, declared at the end of
    /// the output where one is first read, and named bare, which every
    /// module's glob import of its parent brings in.
    pub(crate) fn buffer_enum(&self) -> Result<TokenStream, Unbound> {
        if let Some((name, _)) = &self.unions.borrow().buffer {
            let id = ident(name);
            return Ok(quote! { #id });
        }
        let arms = self.declared_arms(&[(Type::Buffer, None)], &At::default())?;
        let mut table = self.unions.borrow_mut();
        let name = table.declare(&rustify(Kind::Type, &shared::arm_name(&Type::Buffer)));
        let id = ident(&name);
        let doc = Some("A JavaScript buffer: an `ArrayBuffer`, or a view of one.".to_string());
        table.buffer = Some((name, self.enum_item(&id, &arms, &doc)));
        Ok(quote! { #id })
    }

    /// The name of the enum at `loc` of the lib `lib`, which no crate
    /// declares: the output declares it at the end, under its own name,
    /// and names it bare as [`Gen::buffer_enum`] is.
    pub(crate) fn lib_enum(&self, loc: &Location, lib: usize) -> TokenStream {
        let mut table = self.unions.borrow_mut();
        let named = |(at, of, _): &&(Location, usize, String)| at == loc && *of == lib;
        let name = match table.libs.iter().find(named) {
            Some((.., name)) => name.clone(),
            None => {
                let own = loc.path.last().map_or("", String::as_str);
                let name = table.declare(&rustify(Kind::Type, own));
                table.libs.push((loc.clone(), lib, name.clone()));
                name
            }
        };
        let id = ident(&name);
        quote! { #id }
    }

    /// The enum declared at the end of the output.
    pub(crate) fn union_enums(&self) -> TokenStream {
        let table = self.unions.borrow();
        let item = table.buffer.as_ref().map(|(_, item)| item);
        quote! { #item }
    }

    /// The enums the program can hold a value of: one something reads,
    /// as a result, a getter or a callback's argument, one an export
    /// takes, one in an element or a type argument, a class's parameter,
    /// parent or row, and an arm of one it holds. A parameter of an
    /// import that binds each arm holds only its arms' enums, as the
    /// caller gives the arm.
    pub(crate) fn held_enums(&self, ir: &'a Ir, libs: &[&'a Ir]) -> HashSet<Location> {
        let keys = ts_gen_abi::key::Keys::with_libs(ir, libs);
        let mut walk = Held {
            symbols: &self.symbols,
            found: Vec::new(),
            aliases: HashSet::new(),
        };
        self.held_in(&ir.items, &At::default(), &mut walk);
        for k in keys.members() {
            walk.tparams(&k.member.tparams, &k.cx);
            walk.ty(&k.member.result, &k.cx);
            let import = matches!(k.role, ts_gen_abi::key::Role::Import(_));
            for p in &k.member.params {
                let each = self.valued(&p.ty, &k.cx) || self.lone_literal(&p.ty, &k.cx).is_some();
                match import && each {
                    true => {
                        let arms = self.arms_given(&p.ty, &k.cx);
                        arms.iter().for_each(|a| walk.ty(a, &Context::default()));
                    }
                    false => walk.ty(&p.ty, &k.cx),
                }
            }
        }
        let mut held = HashSet::new();
        while let Some((loc, t)) = walk.found.pop() {
            if held.insert(loc) {
                let arms = self.arms_given(&t, &Context::default());
                arms.iter().for_each(|a| walk.ty(a, &Context::default()));
            }
        }
        held
    }

    /// The payload arms of the enum `t` names, absolute.
    fn arms_given(&self, t: &Type, cx: &Context<'_>) -> Vec<Type> {
        let symbols = &self.symbols;
        let arms = ts_gen_abi::union::with_flat(symbols, t, cx, |flat| {
            ts_gen_abi::union::payloads(symbols, flat)
        });
        arms.flatten().unwrap_or_default()
    }

    /// [`Gen::held_enums`] of the classes of `items`: their parameters,
    /// parents and rows.
    fn held_in(&self, items: &'a [Decl], at: &At<'a>, walk: &mut Held<'_, 'a>) {
        for d in items {
            match d {
                Decl::Class(c) => {
                    let cx = at.cx().with_class(c);
                    walk.tparams(&c.tparams, &cx);
                    for r in c.extends.iter().chain(&c.implements) {
                        walk.ty(&Type::Named(r.clone()), &cx);
                    }
                    for (_, t) in c.assoc.iter().flat_map(|a| &a.rows) {
                        walk.ty(t, &cx);
                    }
                }
                Decl::Namespace(n) => self.held_in(&n.items, &at.inside(&n.name), walk),
                Decl::Module(m) => {
                    let at = At {
                        module: Some(&m.spec),
                        ns: Vec::new(),
                    };
                    self.held_in(&m.items, &at, walk);
                }
                Decl::Enum(_) | Decl::Alias(_) | Decl::Member(_) => {}
            }
        }
    }

    /// Whether a parameter of the enum `t`, which binds each arm, is also
    /// taken whole: where the program can hold one
    /// ([`Gen::held_enums`]), and where a lib declares it, since a
    /// program over the lib can read one the lib's own members never do.
    /// Every literal arm is a constant or a value of its primitive, so
    /// none lacks a binding of its own.
    pub(crate) fn takes_whole(&self, t: &Type, cx: &Context<'_>) -> bool {
        let (inner, ..) = self.symbols.empties(t, cx);
        let Type::Named(r) = self.symbols.head(&inner, cx) else {
            return false;
        };
        let Some((loc, TypeDecl::Enum(_))) = self.symbols.resolve_decl(&r.path, cx) else {
            return false;
        };
        self.lib || self.symbols.lib_of(&r.path, cx).is_some() || self.held.contains(&loc)
    }
}

/// The enums a walk of types finds, each with its type, absolute.
struct Held<'s, 'a> {
    symbols: &'s ts_gen_abi::resolve::Symbols<'a>,
    found: Vec<(Location, Type)>,
    /// The aliases walked, so one that reaches itself ends.
    aliases: HashSet<Location>,
}

impl Held<'_, '_> {
    /// Every enum `t`, written in `cx`, names, through its aliases.
    fn ty(&mut self, t: &Type, cx: &Context<'_>) {
        let mut named = Vec::new();
        t.walk(&mut |t| {
            if let Type::Named(_) = t {
                named.push(t.clone());
            }
        });
        for t in named {
            let Type::Named(r) = &t else { continue };
            match self.symbols.resolve_decl(&r.path, cx) {
                Some((loc, TypeDecl::Enum(_))) => {
                    let t = self.symbols.absolute(&t, cx, &HashMap::new());
                    self.found.push((loc, t));
                }
                Some((loc, TypeDecl::Alias(_))) if self.aliases.insert(loc.clone()) => {
                    let head = self.symbols.head(&t, cx);
                    self.ty(&head, cx);
                }
                _ => {}
            }
        }
    }

    fn tparams(&mut self, ps: &[TypeParam], cx: &Context<'_>) {
        for p in ps {
            let bound = match &p.bound {
                Some(Bound::In(rows)) => rows.iter().collect(),
                Some(Bound::Subtype(t)) => vec![t],
                _ => Vec::new(),
            };
            for t in bound.into_iter().chain(&p.default) {
                self.ty(t, cx);
            }
        }
    }
}

/// Which iterable `a` is, where it is the standard library's `Iterable`
/// or `AsyncIterable`, as `lib` tells a path of a lib.
fn iterable(a: &Type, lib: &dyn Fn(&Path) -> bool) -> Option<&'static str> {
    let Type::Named(r) = a else { return None };
    let kind = match r.path.segments.as_slice() {
        [n] if n == "Iterable" => "Iterable",
        [n] if n == "AsyncIterable" => "AsyncIterable",
        _ => return None,
    };
    lib(&r.path).then_some(kind)
}

/// The `is_type_of` of an iterable of `kind`: an object its iterator's
/// symbol is `in`. A string is iterable too, but no object, which `in`
/// would throw on. `js_in` reads the same under either js-sys API.
fn iterable_test(kind: &str) -> TokenStream {
    let symbol = match kind {
        "AsyncIterable" => quote! { async_iterator },
        _ => quote! { iterator },
    };
    quote! {
        |v: &::wasm_bindgen::JsValue| v.is_object()
            && ::wasm_bindgen::JsValue::from(::js_sys::Symbol::#symbol()).js_in(v)
    }
}

/// The variants of the arms `kept`, each named for its literal or its
/// payload, a name used twice numbered. `held` is the type of a list's
/// element.
fn variants(kept: Vec<Kept>, held: &dyn Fn(&Type) -> Option<TokenStream>) -> Vec<Variant> {
    let mut used = HashSet::new();
    let mut out = Vec::new();
    for (ty, payload, test) in kept {
        let base = match (&ty, &payload) {
            (Type::Lit(_), _) => rustify(Kind::Arm, &shared::arm_name(&ty)),
            // An iterable, and the view that is no `Uint8Array`, are
            // named for what they are, where their payload is any value.
            (Type::Named(r), Some(p))
                if matches!(
                    r.path.segments.last().map(String::as_str),
                    Some("Iterable" | "AsyncIterable" | "ArrayBufferView")
                ) && matches!(p.to_string().as_str(), "JsValue" | ":: js_sys :: Object") =>
            {
                r.path.segments.last().cloned().unwrap_or_default()
            }
            // A record is named as written, where it reads as the
            // `Object` of its values, and a list by the name of its
            // elements, whatever they read as.
            (Type::Named(TypeRef { path, .. }), Some(p))
                if matches!(path.segments.last(), Some(n) if n.ends_with("Record"))
                    && p.to_string().starts_with("Object") =>
            {
                rustify(Kind::Type, path.segments.last().map_or("", String::as_str))
            }
            // A typed array is named for its class.
            (Type::Vec(e) | Type::View { elem: e, .. }, Some(p)) => match &**e {
                Type::Scalar(s) => s
                    .typed_array()
                    .map_or_else(|| payload_name(p), str::to_string),
                _ => payload_name(p),
            },
            (Type::Array(e) | Type::ArrBox(e), Some(p)) => match element_name(e, held) {
                Some(name) => format!("VecOf{name}"),
                None => payload_name(p),
            },
            (Type::Tuple(_) | Type::TupleBox(_), Some(_)) => "Tuple".to_string(),
            (_, Some(payload)) => payload_name(payload),
            _ => "JsValue".to_string(),
        };
        let mut name = base.clone();
        let mut n = 2;
        while !used.insert(name.clone()) {
            name = format!("{base}{n}");
            n += 1;
        }
        out.push(Variant {
            name,
            ty,
            payload,
            test,
        });
    }
    out
}

/// `arms`, each type once: a number literal beside another kind of arm a
/// number, and a boolean literal a boolean.
fn normal(arms: Vec<Type>) -> Vec<Type> {
    let ints = arms.iter().all(|a| matches!(a, Type::Lit(Literal::Int(_))));
    let lone = arms.len() == 1;
    let mut out: Vec<Type> = Vec::new();
    for a in arms {
        let a = match a {
            Type::Lit(Literal::Int(_)) if !ints => Type::Scalar(Scalar::F64),
            // A literal alone is the constant of an enum of it.
            Type::Lit(Literal::Float(_)) if !lone => Type::Scalar(Scalar::F64),
            Type::Lit(Literal::Bool(_)) if !lone => Type::Scalar(Scalar::Bool),
            Type::StrBox => Type::Str,
            a => a,
        };
        if !out.contains(&a) {
            out.push(a);
        }
    }
    out
}

/// What names a list of `e` in its variant, where its type does: a
/// declaration, a tuple, a union or an element that can be empty, or a
/// list, which is named for what it holds: as `held` types it, where
/// that is none of these.
fn element_name(e: &Type, held: &dyn Fn(&Type) -> Option<TokenStream>) -> Option<String> {
    match e {
        Type::Array(e) | Type::ArrBox(e) => {
            let of = element_name(e, held).or_else(|| Some(payload_name(&held(e)?)))?;
            Some(format!("VecOf{of}"))
        }
        Type::Tuple(_) | Type::TupleBox(_) => Some("Tuple".into()),
        Type::Named(r) => r.path.segments.last().map(|name| rustify(Kind::Type, name)),
        Type::Str | Type::StrBox => Some("String".into()),
        // An element that is one of several is any value by name.
        Type::Union(_) | Type::Nullable(..) | Type::Buffer => Some("JsValue".into()),
        _ => None,
    }
}

/// The name of a tuple variant: its payload's Rust type, a list as
/// `VecOf` its element and a safe integer as `Safe` its integer.
fn payload_name(payload: &TokenStream) -> String {
    let mut head = String::new();
    let mut tokens = payload.clone().into_iter();
    for t in tokens.by_ref() {
        match t {
            TokenTree::Ident(id) => head = id.to_string(),
            TokenTree::Punct(p) if p.as_char() == '<' => break,
            _ => {}
        }
    }
    let rest: TokenStream = tokens.collect();
    match head.as_str() {
        "Vec" => format!("VecOf{}", payload_name(&rest)),
        // Two widths are two arms.
        "SafeInteger" => format!("Safe{}", payload_name(&rest)),
        _ if head.starts_with(char::is_lowercase) => {
            let (first, tail) = head.split_at(1);
            format!("{}{tail}", first.to_uppercase())
        }
        _ => rustify(Kind::Type, &head),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{rust, warnings, GenerateOptions};

    fn has(out: &str, item: &str) {
        assert!(out.contains(item), "no `{item}` in:\n{out}");
    }

    fn check(ir: &str, options: &GenerateOptions, items: &[&str]) {
        let out = rust(ir, options);
        items.iter().for_each(|item| has(&out, item));
    }

    fn all(out: &str, items: &[&str]) {
        items.iter().for_each(|item| has(out, item));
    }

    fn mono() -> GenerateOptions {
        GenerateOptions::new().experimental_generic_mono(true)
    }

    #[test]
    fn an_enum_of_payloads_is_an_enum_of_their_rust_types_a_read_is() {
        let out = rust(
            "ir 1;\nclass Leaf {}\nenum Body { Text(str); Leaf(Leaf); }\nenum Size { @js(\"auto\") Auto; Number(f64); }\nclass A { get body(): Body; find(): Body!; get size(): Size; }",
            &GenerateOptions::new(),
        );
        all(&out, &["pub fn body(this: &A) -> Body;", "pub fn find(this: &A) -> Option<Body>;", "#[wasm_bindgen(private)]\n#[derive(Clone, Debug)]\npub enum Body {\n    String(String),\n    Leaf(Leaf),\n}", "pub enum Size {\n    Auto = \"auto\",\n    F64(f64),\n}"]);
        assert_eq!(out.matches("pub enum Body").count(), 1, "{out}");
    }

    #[test]
    fn a_list_borrows_its_enum_which_converts_from_each_source_of_a_payload() {
        let ir = "ir 1;\nclass Day {}\nenum DayLike { Day(Day); Text(str); @js(\"none\") None; Number(f64); }\ninterface Cal { find(days: arr<DayLike>): DayLike; }";
        for options in [GenerateOptions::new(), mono()] {
            let out = rust(ir, &options);
            let sources = [
                "Day",
                "&Day",
                "&str",
                "::std::string::String",
                "&::std::string::String",
                "::js_sys::JsString",
                "&::js_sys::JsString",
                "f64",
            ];
            for source in sources {
                let conversion = format!("impl ::core::convert::From<{source}> for DayLike {{");
                has(&out, &conversion);
            }
            // A literal converts from nothing.
            let conversions = out.matches("impl ::core::convert::From<").count();
            assert_eq!(conversions, sources.len(), "{out}");
            has(&out, "days: &[DayLike])");
            assert!(!out.contains("Into<"), "{out}");
        }
    }

    #[test]
    fn arms_of_one_rust_payload_are_one_variant_with_one_conversion_from_a_source() {
        let out = rust(
            "ir 1;\nenum X { A(str); B(Str); C(arr<str>); D(arr<Str>); E(Any); }\nuse(x: X);",
            &GenerateOptions::new(),
        );
        has(&out, "pub enum X {\n    String(String),\n    VecOfString(Vec<String>),\n    JsValue(JsValue),\n}");
        for source in ["&str", "Vec<String>", "JsValue"] {
            let conversion = format!("impl ::core::convert::From<{source}> for X {{");
            assert_eq!(out.matches(&conversion).count(), 1, "{out}");
        }
    }

    #[test]
    fn a_parameter_of_a_payload_enum_is_a_binding_per_arm() {
        check("ir 1;\nclass Opts {}\nenum Value { Text(str); Number(f64); }\nshow();\nshow(value: Value);\nshow(value: Value, opts: Opts);", &GenerateOptions::new(), &[
                "pub fn show();",
                "pub fn show_with_str(value: &str);",
                "pub fn show_with_f64(value: f64);",
                "pub fn show_with_str_and_opts(value: &str, opts: &Opts);",
                "pub fn show_with_f64_and_opts(value: f64, opts: &Opts);",
            ]);
    }

    #[test]
    fn a_parameter_passes_a_literal_arm_and_borrows_an_enum_that_is_an_arm() {
        check(
            "ir 1;\nclass Leaf {}\nenum Inner { @js(\"a\") A; Number(f64); }\nenum Outer { Inner(Inner); Leaf(Leaf); }\nenum Deep { @js(\"z\") Z; Outer(Outer); }\nnest(p: Outer, q: Deep);\nread(): Deep;",
            &GenerateOptions::new(),
            &[
                // An enum that is an arm is itself and its own arms, one
                // level down, its literals among them.
                "pub fn nest(p: &Outer, q: &Deep);",
                "pub fn nest_with_inner_and_deep(p: &Inner, q: &Deep);",
                "pub fn nest_with_leaf_and_outer(p: &Leaf, q: &Outer);",
                "pub fn nest_with_f64_and_inner(p: f64, q: &Inner);",
                "pub fn nest_z(p: &Outer) {\n    __nest_z(p, \"z\")\n}",
                "pub fn nest_z_with_leaf(p: &Leaf) {\n    __nest_z_with_leaf(p, \"z\")\n}",
                "pub fn nest_a_z() {",
                "pub enum Outer {\n    A = \"a\",\n    F64(f64),\n    Leaf(Leaf),\n}",
                "pub enum Deep {\n    Z = \"z\",\n    A = \"a\",\n    F64(f64),\n    Leaf(Leaf),\n}",
            ],
        );
    }

    #[test]
    fn two_union_parameters_are_named_in_full() {
        check(
            "ir 1;\nclass A {}\nclass B {}\nenum AB { A(A); B(B); }\ncompare(one: AB, two: AB);",
            &GenerateOptions::new(),
            &[
                "pub fn compare(one: &A, two: &A);",
                "pub fn compare_with_b_and_a(one: &B, two: &A);",
                "pub fn compare_with_a_and_b(one: &A, two: &B);",
                "pub fn compare_with_b_and_b(one: &B, two: &B);",
            ],
        );
    }

    #[test]
    fn a_setter_of_a_union_is_a_setter_per_arm() {
        check("ir 1;\nenum Id { Text(str); Number(f64); }\ninterface S { set id(value: Id); }", &GenerateOptions::new(), &["#[wasm_bindgen(method, setter)]\n    pub fn set_id(this: &S, val: &str);", "#[wasm_bindgen(method, setter, js_name = \"id\")]\n    pub fn set_id_with_f64(this: &S, val: f64);"]);
    }

    #[test]
    fn a_union_written_where_a_type_is_has_no_binding() {
        let ir = "ir 1;\nread(): f64 | str;\ntake(x: str | f64);\neach(x: str | f64);\nlist(x: arr<str | f64>);";
        let out = rust(ir, &GenerateOptions::new());
        assert!(!out.contains("fn "), "{out}");
        let said = warnings(ir, &GenerateOptions::new());
        let skipped = ["read", "take", "each", "list"]
            .map(|f| format!("`{f}`: no binding for a union the IR declares no enum for; skipped"));
        assert_eq!(said, skipped.join("\n"));
    }

    #[test]
    fn a_list_of_lists_is_named_for_what_they_hold() {
        let ir = "ir 1;\nenum A { No(bool); L(arr<arr<f64>>); }\nenum B { No(bool); L(Arr<arr<arr<U8>>>); }\nenum C { No(bool); L(arr<arr<u53>>); }\nenum D { No(bool); L(arr<arr<Any>>); }\nenum E { No(f64); L(arr<arr<bool>>); }\nenum F { No(bool); L(arr<arr<fn()>>); }\ninterface K { get a(): A; get b(): B; get c(): C; get d(): D; get e(): E; get f(): F; }";
        for options in [GenerateOptions::new(), mono()] {
            check(
                ir,
                &options,
                &[
                    "VecOfVecOfF64(Vec<Array<Number>>),",
                    "VecOfVecOfVecOfU8(Vec<Array<Array<Number>>>),",
                    "VecOfVecOfSafeU64(Vec<Array<Number>>),",
                    "VecOfVecOfJsValue(Vec<Array>),",
                    "VecOfVecOfBool(Vec<Array<Boolean>>),",
                    "VecOfVecOfFunction(Vec<Array<Function<fn() -> Undefined>>>),",
                ],
            );
        }
    }

    const TESTED: &str = "ir 1;\nclass R2Object { get key(): str; }\n@js(instance = [body, bodyUsed]) interface R2ObjectBody extends R2Object { get body(): str; get bodyUsed(): bool; }\n@js(instance = [kind = \"ok\"]) interface Ok { get kind(): str; }\n@js(instance = [kind = \"fail\"] | [kind = \"fatal\", code = -1, lost = null, hard = true, rate = 0.5]) interface Fail { get kind(): str; }\ninterface Plain { get a(): f64; }\n";

    #[test]
    fn an_instance_is_the_test_of_its_type() {
        let ir = format!("{TESTED}@js(instance = DOMException[name = \"AbortError\"]) interface AbortError {{ get name(): str; }}\n@js(instance = R2Object) interface Whole extends R2Object {{}}\n@js(instance = ns.Deep | R2Object | Whole) interface Either {{}}\n@js(instance = Shape[sides = 4]) class Shape {{ get sides(): f64; }}\nnamespace ns {{ @js(name = \"Deeper\") class Deep {{}} }}\nclass C {{ a(): R2ObjectBody; b(): Ok; c(): Fail; d(): Plain; e(): AbortError; f(): Whole; g(): Either; h(): Shape; }}");
        let ir_of = ts_gen_abi::text::parse(&ir).expect("the IR parses");
        let made = crate::generate_from_ir(ir_of, None, |_| {}, &GenerateOptions::new());
        let (out, _) = made.expect("the IR generates");
        all(
            &out,
            &[
                // A property that is only there is its name alone.
                "(extends = R2Object , extends = Object , is_type_of = { body , bodyUsed })]",
                "is_type_of = { kind : \"ok\" })]",
                "is_type_of = { kind : \"fail\" } | { kind : \"fatal\" , code : - 1 , lost : null , hard : true , rate : 0.5 })]",
                // A class is the Rust type that imports it, another
                // crate's in full for one the IR doesn't declare.
                "is_type_of = :: web_sys :: DomException & { name : \"AbortError\" })]",
                // A path alone would be a Rust function.
                "is_type_of = R2Object & { })]",
                // A class is named by its Rust path, whatever its name
                // in JS, and a test written in terms of another is that
                // test.
                "is_type_of = ns :: Deep | R2Object)]",
                "(extends = Object , is_type_of = Shape & { sides : 4 })]",
                // An interface with no `instance` is any object.
                "(extends = Object , is_type_of = JsValue :: is_object)]",
            ],
        );
        assert!(!out.contains("use ::web_sys"), "{out}");
        assert_eq!(warnings(&ir, &GenerateOptions::new()), "");
    }

    #[test]
    fn a_property_is_named_as_js_names_it() {
        // Any word of JS names a property, a keyword and a literal's
        // too, and a name that is no identifier in Rust is a string.
        let ir = "ir 1;\n@js(instance = [true, false = 1, null, self, type = \"x\", $ref, _]) interface Flags { get type(): str; }\nclass C { a(): Flags; }";
        check(
            ir,
            &GenerateOptions::new(),
            &["is_type_of = { true , false : 1 , null , self , type : \"x\" , \"$ref\" , \"_\" })]"],
        );
    }

    /// A module's tests of a global class, of a namespace's, of another
    /// module's and of its own, and the globals' of a module's.
    const PLACED: &str = "ir 1;\nclass Shape {}\nnamespace ns { class Deep {} }\nmodule \"other\" {\n  class Far {}\n  export { Far };\n}\nmodule \"m\" {\n  class Local {}\n  @js(instance = Shape[sides = 4]) interface Square { get sides(): f64; }\n  @js(instance = Local[sides = 3] | [flat = true]) interface Tri { get sides(): f64; }\n  @js(instance = \"other\".Far[at: Shape, to: ns.Deep, by: Date]) interface Sent {}\n  namespace inner { @js(instance = Local[to: ns.Deep]) interface Held {} }\n  enum Moduled { @js(instance = Local[at: Shape]) Local(Local); Tri(Tri); }\n  class C { a(): Square; b(): Tri; c(): Sent; d(): inner.Held; e(): Moduled; }\n  export { C, Local, Square, Tri, Sent, inner };\n}\n@js(instance = [by: \"m\".Local]) interface Out {}\nenum Global { @js(instance = \"m\".Local[sides = 3]) Local(\"m\".Local); @js(instance = Shape[at: \"m\".Local] | ns.Deep) Shape(Shape); Out(Out); }\nclass D { a(): Out; b(): Global; }";

    #[test]
    fn a_class_is_the_path_of_its_rust_type_from_where_the_test_is_written() {
        let roots = ["m", "other"].map(|m| crate::Root::Module(m.into()));
        let options =
            GenerateOptions::new().roots([crate::Root::Global].into_iter().chain(roots).collect());
        let out = rust(PLACED, &options);
        all(
            &out,
            &[
                // In a module's block, whose own classes are in scope.
                "is_type_of = super :: Shape & { sides : 4 })]",
                "is_type_of = Local & { sides : 3 } | { flat : true })]",
                "is_type_of = super :: other :: Far & { at : super :: Shape , to : super :: ns :: Deep , by : :: js_sys :: Date })]",
                "is_type_of = super :: Local & { to : super :: super :: ns :: Deep })]",
                // On a variant, from the module of its enum.
                "# [wasm_bindgen (is_type_of = Local & { at : super :: Shape })]\n        Local(Local),",
                // Among the globals.
                "is_type_of = { by : m :: Local })]",
                "# [wasm_bindgen (is_type_of = m :: Local & { sides : 3 })]\n    Local(m::Local),",
                "# [wasm_bindgen (is_type_of = Shape & { at : m :: Local } | ns :: Deep)]\n    Shape(Shape),",
            ],
        );
        assert_eq!(warnings(PLACED, &options), "");
    }

    #[test]
    fn a_generic_class_is_named_by_its_rust_type_without_arguments() {
        // `Box` is `Box_` in Rust, beside the prelude's.
        let ir = "ir 1;\nclass Box<T> { get value(): T; }\nclass Pair<A, B> { get a(): A; get b(): B; }\n@js(instance = Box[kind = \"full\", of: Pair]) interface Full extends Box<str> { get kind(): str; }\nclass C { a(): Full; }";
        for options in [GenerateOptions::new(), mono()] {
            check(
                ir,
                &options,
                &["is_type_of = Box_ & { kind : \"full\" , of : Pair })]"],
            );
        }
    }

    #[test]
    fn a_test_that_names_a_class_with_no_rust_type_isnt_stated() {
        // A global no crate is known to declare, and a class of the IR
        // the roots don't hold, which the output declares no type for.
        let ir = "ir 1;\n@js(instance = Nowhere[kind = \"a\"]) interface Lost { get kind(): str; }\n@js(instance = [at: Nowhere] | [kind = \"b\"]) interface Kind { get kind(): str; }\n@js(instance = Nowhere[sides = 4]) class Shape { get sides(): f64; }\nclass C { a(): Lost; b(): Kind; c(): Shape; }";
        let out = rust(ir, &GenerateOptions::new());
        all(
            &out,
            &[
                "is_type_of = JsValue :: is_object)]\n    #[derive(Debug, Clone, PartialEq, Eq)]\n    pub type Lost;",
                "is_type_of = JsValue :: is_object)]\n    #[derive(Debug, Clone, PartialEq, Eq)]\n    pub type Kind;",
                // A class is then any instance of it.
                "# [wasm_bindgen (extends = Object)]\n    #[derive(Debug, Clone, PartialEq, Eq)]\n    pub type Shape;",
            ],
        );
        assert_eq!(
            warnings(ir, &GenerateOptions::new()).lines().collect::<Vec<_>>(),
            [
                "`Lost`: any object is one, as its test `Nowhere[kind = \"a\"]` isn't stated, which names a class that has no type in Rust",
                "`Kind`: any object is one, as its test `[at: Nowhere] | [kind = \"b\"]` isn't stated, which names a class that has no type in Rust",
                "`Shape`: any instance of its class is one, as its test `Nowhere[sides = 4]` isn't stated, which names a class that has no type in Rust",
            ]
        );
        let options = GenerateOptions::new().roots(vec![crate::Root::Module("m".into())]);
        let out = rust(PLACED, &options);
        all(
            &out,
            &[
                "is_type_of = JsValue :: is_object)]\n        #[derive(Debug, Clone, PartialEq, Eq)]\n        pub type Square;",
                "is_type_of = Local & { sides : 3 } | { flat : true })]",
            ],
        );
        has(
            &warnings(PLACED, &options),
            "`\"m\".Square`: any object is one, as its test `Shape[sides = 4]` isn't stated, which names a class that has no type in Rust",
        );
    }

    /// The whole output of `ir`, its `use`s too, with the module `lib`
    /// at the top level, `external` mapped and the modules `roots`
    /// emitted beside the globals.
    fn whole(ir: &str, lib: Option<&str>, external: &str, roots: &[&str]) -> String {
        let ir = ts_gen_abi::text::parse(ir).expect("the IR parses");
        let roots = roots.iter().map(|m| crate::Root::Module((*m).into()));
        let options =
            GenerateOptions::new().roots([crate::Root::Global].into_iter().chain(roots).collect());
        let made = crate::generate_from_ir(ir, lib, |map| map.add_mappings(external), &options);
        made.expect("the IR generates").0
    }

    #[test]
    fn another_crates_class_is_its_full_path_whatever_the_output_names_its_name() {
        // The library's `Map` is re-exported under its name beside the
        // globals, where the glob import of `js_sys` no longer has it.
        let ir = "ir 1;\nwith std;\n@js(instance = Map[kind = \"t\"]) interface Tagged extends Map<Str, Str> { get kind(): str; }\n@js(instance = \"lib\".Map[kind = \"t\"]) interface Zoomed { get kind(): str; }\nenum Either { @js(instance = Map[at: Map]) Tagged(Tagged); Zoomed(Zoomed); }\ntagged(): Tagged;\nzoomed(): Zoomed;\neither(): Either;\nmodule \"lib\" {\n  class Map { get zoom(): f64; }\n  @js(instance = Map[zoom = 1]) interface Near extends Map {}\n  @js(instance = .Map[zoom = 1]) interface Far {}\n  near(): Near;\n  far(): Far;\n  export { Map, near, far };\n}";
        let out = whole(ir, Some("lib"), "", &["lib"]);
        all(
            &out,
            &[
                "pub use Map_ as Map;",
                "is_type_of = :: js_sys :: Map & { kind : \"t\" })]\n    #[derive(Debug, Clone, PartialEq, Eq)]\n    pub type Tagged;",
                "is_type_of = Map_ & { kind : \"t\" })]\n    #[derive(Debug, Clone, PartialEq, Eq)]\n    pub type Zoomed;",
                "# [wasm_bindgen (is_type_of = :: js_sys :: Map & { at : :: js_sys :: Map })]\n    Tagged(Tagged),",
                "is_type_of = Map_ & { zoom : 1 })]\n    #[derive(Debug, Clone, PartialEq, Eq)]\n    pub type Near;",
                "is_type_of = :: js_sys :: Map & { zoom : 1 })]\n    #[derive(Debug, Clone, PartialEq, Eq)]\n    pub type Far;",
            ],
        );
        // In the module of a module under the library's, which reads
        // the library's names through its glob import of it.
        let ir = "ir 1;\nwith std;\nmodule \"lib\" {\n  class Map { get zoom(): f64; }\n  export { Map };\n}\nmodule \"lib/sub\" {\n  @js(instance = Map[kind = \"t\"]) interface Tagged extends Map<Str, Str> { get kind(): str; }\n  g(): Tagged;\n  export { g, Tagged };\n}";
        let out = whole(ir, None, "", &["lib", "lib/sub"]);
        all(
            &out,
            &[
                "pub use Map_ as Map;",
                "is_type_of = :: js_sys :: Map & { kind : \"t\" })]",
            ],
        );
        // A namespace and a module that declare a class of the name of
        // a global's, and an alias and an enum of one.
        let ir = "ir 1;\nwith std;\ntype Set = str;\nenum WeakMap { A(str); B(f64); }\n@js(instance = Set[a]) interface Aliased {}\n@js(instance = WeakMap[a]) interface Listed {}\naliased(s: Set, m: WeakMap): Aliased;\nlisted(): Listed;\nnamespace ns {\n  class Date { foo(): f64; }\n  class Blob { foo(): f64; }\n  @js(instance = .Date[a]) interface GlobalDated {}\n  @js(instance = Date[a]) interface LocalDated {}\n  @js(instance = [at: .Blob, on: Blob]) interface Kinds {}\n  class C { a(): GlobalDated; b(): LocalDated; c(): Kinds; }\n}\nmodule \"m\" {\n  class Date { foo(): f64; }\n  @js(instance = .Date[a]) interface GlobalDated {}\n  @js(instance = DOMException[a]) interface Failed {}\n  class C { a(): GlobalDated; b(): Failed; }\n  export { C, Date };\n}";
        let out = whole(ir, None, "", &["m"]);
        all(
            &out,
            &[
                "is_type_of = :: js_sys :: Set & { a })]",
                "is_type_of = :: js_sys :: WeakMap & { a })]",
                "is_type_of = :: js_sys :: Date & { a })]\n        #[derive(Debug, Clone, PartialEq, Eq)]\n        pub type GlobalDated;",
                "is_type_of = Date_ & { a })]\n        #[derive(Debug, Clone, PartialEq, Eq)]\n        pub type LocalDated;",
                "is_type_of = { at : :: web_sys :: Blob , on : Blob })]",
                "is_type_of = :: web_sys :: DomException & { a })]",
            ],
        );
        assert_eq!(out.matches(":: js_sys :: Date & { a }").count(), 2, "{out}");
    }

    #[test]
    fn a_class_of_a_test_brings_no_import_into_the_output() {
        // A `use` of the global's name would be the library's type twice.
        let ir = "ir 1;\nwith std;\n@js(instance = Blob[a]) interface X {}\n@js(instance = [p: Headers]) interface Y {}\nenum Z { @js(instance = Request[q: URIError]) X(X); Y(Y); }\nx(): X;\ny(): Y;\nz(): Z;\nmodule \"lib\" {\n  class Blob { get size(): f64; go(): Other; }\n  class Headers { get size(): f64; go(): Other; }\n  class Other { get size(): f64; }\n  export { Blob, Headers, Other };\n}";
        let out = whole(ir, Some("lib"), "", &["lib"]);
        all(
            &out,
            &[
                "is_type_of = :: web_sys :: Blob & { a })]",
                "is_type_of = { p : :: web_sys :: Headers })]",
                "# [wasm_bindgen (is_type_of = :: web_sys :: Request & { q : :: js_sys :: UriError })]\n    X(X),",
                "pub type Blob;",
                "pub type Headers;",
            ],
        );
        let (uses, _) = out.split_once("#[wasm_bindgen]").expect("an item");
        assert_eq!(
            uses.lines()
                .filter(|l| l.starts_with("use "))
                .collect::<Vec<_>>(),
            ["use js_sys::*;", "use wasm_bindgen::prelude::*;"],
            "{out}"
        );
    }

    #[test]
    fn a_class_an_external_maps_is_the_path_it_is_mapped_to() {
        // By its name, by its qualified name, by its namespace, by its
        // module and by a prefix of its module, heading a test and as
        // the kind of a property.
        let ir = "ir 1;\nwith std;\n@js(instance = Mapped[a] | Temporal.Instant[b] | Geo.Point[c] | Intl.Collator[d] | \"x:foo\".Foo[e] | \"x:foo\".inner.Deep[f] | \"node:buffer\".Buffer[g]) interface Ext {}\n@js(instance = [a: Mapped, b: Temporal.Instant, c: Geo.Point, d: Intl.Collator, e: \"x:foo\".Foo, f: \"x:foo\".inner.Deep, g: \"node:buffer\".Buffer]) interface Kinds {}\nclass C { a(): Ext; b(): Kinds; }\nmodule \"x:foo\" { class Foo { go(): unit; } namespace inner { class Deep { go(): unit; } } export { Foo, inner }; }\nmodule \"node:buffer\" { class Buffer { go(): unit; } export { Buffer }; }";
        let external = "Mapped=crate::ext::Mapped,Temporal.Instant=::temporal::Instant,Geo.*=geo::*,x:foo=crate::ext,node:*=node_sys::*";
        let out = whole(ir, None, external, &[]);
        all(
            &out,
            &[
                "is_type_of = crate :: ext :: Mapped & { a } | :: temporal :: Instant & { b } | geo :: Point & { c } | :: js_sys :: Intl :: Collator & { d } | crate :: ext :: Foo & { e } | crate :: ext :: inner :: Deep & { f } | node_sys :: buffer :: Buffer & { g })]",
                "is_type_of = { a : crate :: ext :: Mapped , b : :: temporal :: Instant , c : geo :: Point , d : :: js_sys :: Intl :: Collator , e : crate :: ext :: Foo , f : crate :: ext :: inner :: Deep , g : node_sys :: buffer :: Buffer })]",
            ],
        );
        assert!(
            !out.contains("\nuse crate") && !out.contains("\nuse node_sys"),
            "{out}"
        );
    }

    #[test]
    fn a_value_of_a_module_that_is_no_class_of_the_irs_is_no_global() {
        // What a module exports under a name is no global of the name,
        // whatever crate declares the global: it is the type a mapping
        // of the module has for it, and has no type with none.
        let ir = "ir 1;\nwith std;\n@js(instance = \"m\".Blob[a]) interface A {}\n@js(instance = [p: \"m\".Date]) interface B {}\n@js(instance = \"ext:x\".Thing[a] | [p: \"ext:x\".inner.Deep] | \"node:buffer\".Buffer) interface C {}\nclass K {}\nenum E { @js(instance = \"m\".Blob[b]) A(A); K(K); }\nclass D { a(): A; b(): B; c(): C; e(): E; }\nmodule \"m\" {\n  get Blob(): f64;\n  get Date(): f64;\n  @js(instance = Date[a] | Blob[b]) interface In {}\n  g(): In;\n  export { Blob, Date, g };\n}";
        let external = "ext:x=crate::ext,node:*=node_sys::*,Thing=crate::Other";
        let out = whole(ir, None, external, &["m"]);
        all(
            &out,
            &[
                "is_type_of = JsValue :: is_object)]\n    #[derive(Debug, Clone, PartialEq, Eq)]\n    pub type A;",
                "is_type_of = JsValue :: is_object)]\n    #[derive(Debug, Clone, PartialEq, Eq)]\n    pub type B;",
                "is_type_of = crate :: ext :: Thing & { a } | { p : crate :: ext :: inner :: Deep } | node_sys :: buffer :: Buffer)]",
                "pub enum E {\n    K(K),\n    A(A),\n}",
                // A name alone in the module is the global.
                "is_type_of = :: js_sys :: Date & { a } | :: web_sys :: Blob & { b })]",
            ],
        );
        let ir = ts_gen_abi::text::parse(ir).expect("the IR parses");
        let made = crate::generate_from_ir(ir, None, |_| {}, &GenerateOptions::new());
        let (_, diagnostics) = made.expect("the IR generates");
        assert_eq!(
            diagnostics.warnings,
            [
                "`A`: any object is one, as its test `Blob[a]` isn't stated, which names a class that has no type in Rust",
                "`B`: any object is one, as its test `[p: Date]` isn't stated, which names a class that has no type in Rust",
                "`C`: any object is one, as its test `Thing[a] | [p: inner.Deep] | Buffer` isn't stated, which names a class that has no type in Rust",
                "`E`: its arm `A` is read by its type's test, not by `Blob[b]`, which names a class that has no type in Rust",
            ]
        );
    }

    /// A type with a test of every way an `--external` maps a class and
    /// an enum with a variant of one, in each module of the output: at
    /// the root, in a namespace and one under it, in a module's block
    /// and its namespaces, and in the block of a module two deep.
    fn mapped_at_each_depth(lead: &str, options: GenerateOptions) -> String {
        let block = |n: usize| {
            format!(
                "@js(instance = \"x:foo\".Foo[a] | Mapped[b] | Temporal.Instant[c] | Geo.Point[d] | \"node:buffer\".Buffer[e] | \"ext:x\".Thing[f] | [p: \"x:foo\".Foo]) interface I{n} {{}}\nenum E{n} {{ @js(instance = \"x:foo\".Foo[z] | \"ext:x\".Thing[y]) I(I{n}); Rest(str); }}\nf{n}(m: \"x:foo\".Foo): E{n};\n"
            )
        };
        let ir = format!(
            "ir 1;\nwith std;\nmodule \"x:foo\" {{ class Foo {{ go(): unit; }} export {{ Foo }}; }}\nmodule \"node:buffer\" {{ class Buffer {{ go(): unit; }} export {{ Buffer }}; }}\n{}namespace ns {{\n{}namespace deep {{\n{}}}\n}}\nmodule \"m\" {{\n{}namespace mns {{\n{}namespace mdeep {{\n{}}}\n}}\nexport {{ I3, E3, f3, mns }};\n}}\nmodule \"lib/sub\" {{\n{}export {{ I6, E6, f6 }};\n}}",
            block(0), block(1), block(2), block(3), block(4), block(5), block(6)
        );
        let ir = ts_gen_abi::text::parse(&ir).expect("the IR parses");
        let roots = ["m", "lib/sub"].map(|m| crate::Root::Module(m.into()));
        let options = options.roots([crate::Root::Global].into_iter().chain(roots).collect());
        let external = format!(
            "x:foo={lead}ext,Mapped={lead}ext::Mapped,Temporal.Instant={lead}ext::Instant,Geo.*={lead}ext::*,node:*={lead}ext::*,ext:x={lead}ext"
        );
        let made = crate::generate_from_ir(ir, None, |map| map.add_mappings(&external), &options);
        made.expect("the IR generates").0
    }

    /// The test of the type and of the variant of the block `n` of
    /// [`mapped_at_each_depth`], `depth` modules below the root, each
    /// class under `ext`, and a signature there, which names a class by
    /// the root's `use` of it.
    fn names_each_under(out: &str, n: usize, depth: usize, ext: &str) {
        let pad = "    ".repeat(depth + 1);
        all(
            out,
            &[
                &format!("is_type_of = {ext} :: Foo & {{ a }} | {ext} :: Mapped & {{ b }} | {ext} :: Instant & {{ c }} | {ext} :: Point & {{ d }} | {ext} :: buffer :: Buffer & {{ e }} | {ext} :: Thing & {{ f }} | {{ p : {ext} :: Foo }})]\n{pad}#[derive(Debug, Clone, PartialEq, Eq)]\n{pad}pub type I{n};"),
                &format!("# [wasm_bindgen (is_type_of = {ext} :: Foo & {{ z }} | {ext} :: Thing & {{ y }})]\n{pad}I{n}(I{n}),"),
                &format!("pub fn f{n}(m: &Foo) -> "),
            ],
        );
    }

    /// `ext` as a path of `lead`, led to the root from `depth` modules
    /// below it.
    fn from_below(depth: usize, lead: &str) -> String {
        format!("{}{lead}ext", "super :: ".repeat(depth))
    }

    #[test]
    fn a_path_an_external_maps_from_the_root_is_as_given_at_the_root() {
        for options in [GenerateOptions::new(), mono()] {
            let out = mapped_at_each_depth("super::", options.clone());
            names_each_under(&out, 0, 0, "super :: ext");
            has(&out, "\nuse super::ext::Foo;\n");
            let out = mapped_at_each_depth("self::", options);
            names_each_under(&out, 0, 0, "self :: ext");
            has(&out, "\nuse self::ext::Foo;\n");
        }
    }

    #[test]
    fn a_path_an_external_maps_from_the_root_is_led_to_it_from_a_namespace() {
        for options in [GenerateOptions::new(), mono()] {
            let out = mapped_at_each_depth("super::", options.clone());
            names_each_under(&out, 1, 1, &from_below(1, "super :: "));
            names_each_under(&out, 2, 2, &from_below(2, "super :: "));
            // `self` is the root: a `super` up for each module.
            let out = mapped_at_each_depth("self::", options);
            names_each_under(&out, 1, 1, &from_below(1, ""));
            names_each_under(&out, 2, 2, &from_below(2, ""));
        }
    }

    #[test]
    fn a_path_an_external_maps_from_the_root_is_led_to_it_from_a_modules_block() {
        for options in [GenerateOptions::new(), mono()] {
            let out = mapped_at_each_depth("super::", options.clone());
            names_each_under(&out, 3, 1, &from_below(1, "super :: "));
            names_each_under(&out, 6, 2, &from_below(2, "super :: "));
            let out = mapped_at_each_depth("self::", options);
            names_each_under(&out, 3, 1, &from_below(1, ""));
            names_each_under(&out, 6, 2, &from_below(2, ""));
        }
    }

    #[test]
    fn a_path_an_external_maps_from_the_root_is_led_to_it_from_a_namespace_of_a_module() {
        for options in [GenerateOptions::new(), mono()] {
            let out = mapped_at_each_depth("super::", options.clone());
            names_each_under(&out, 4, 2, &from_below(2, "super :: "));
            names_each_under(&out, 5, 3, &from_below(3, "super :: "));
            let out = mapped_at_each_depth("self::", options);
            names_each_under(&out, 4, 2, &from_below(2, ""));
            names_each_under(&out, 5, 3, &from_below(3, ""));
        }
    }

    #[test]
    fn a_path_an_external_maps_from_no_module_is_as_given_wherever_it_is_written() {
        let depths = [0, 1, 2, 1, 2, 3, 2];
        for options in [GenerateOptions::new(), mono()] {
            for (lead, ext) in [
                ("crate::", "crate :: ext"),
                ("::other::", ":: other :: ext"),
                ("other::", "other :: ext"),
                ("", "ext"),
            ] {
                let out = mapped_at_each_depth(lead, options.clone());
                for (n, depth) in depths.into_iter().enumerate() {
                    names_each_under(&out, n, depth, ext);
                }
            }
        }
    }

    #[test]
    fn an_alternative_no_value_passes_is_left_out() {
        // No value is an instance of an interface with no test, and no
        // property is two literals, or a literal and another kind.
        let ir = "ir 1;\ninterface Plain {}\n@js(instance = [kind = \"a\"] | [kind = \"b\"]) interface Wide { get kind(): str; }\n@js(instance = Wide[kind = \"b\"]) interface Narrow extends Wide {}\n@js(instance = Plain[a] | [b]) interface Named {}\n@js(instance = [p = \"a\", p: f64] | [q]) interface Kinded {}\nclass C { a(): Narrow; b(): Named; c(): Kinded; }";
        let out = rust(ir, &GenerateOptions::new());
        all(
            &out,
            &[
                "(extends = Wide , extends = Object , is_type_of = { kind : \"b\" })]",
                "(extends = Object , is_type_of = { b })]",
                "(extends = Object , is_type_of = { q })]",
            ],
        );
        assert_eq!(warnings(ir, &GenerateOptions::new()), "");
    }

    #[test]
    fn a_test_no_value_passes_is_a_function_that_is_false() {
        // With no alternative left, the test is the IR's still: no
        // value is the type, or the variant.
        let ir = "ir 1;\ninterface Plain {}\n@js(instance = [kind = \"a\"] | [kind = \"b\"]) interface Wide { get kind(): str; }\n@js(instance = [b]) interface Named {}\n@js(instance = Plain[a]) interface Unnamed {}\n@js(instance = Wide[kind = \"c\"]) interface Neither {}\n@js(instance = [a: f64]) interface Counted {}\n@js(instance = Counted[a = \"x\"]) interface Worded {}\n@js(instance = Sole[kind = 1, kind = 2]) class Sole {}\nenum E { @js(instance = Wide[kind = \"c\"]) Wide(Wide); Named(Named); }\nenum F { Unnamed(Unnamed); Plain(Plain); Named(Named); }\nclass C { d(): Unnamed; e(): Neither; f(): Sole; g(): E; h(): Worded; i(): F; }";
        let out = rust(ir, &GenerateOptions::new());
        all(
            &out,
            &[
                "(extends = Object , is_type_of = | _ | false)]\n    #[derive(Debug, Clone, PartialEq, Eq)]\n    pub type Unnamed;",
                "(extends = Object , is_type_of = | _ | false)]\n    #[derive(Debug, Clone, PartialEq, Eq)]\n    pub type Neither;",
                "(extends = Object , is_type_of = | _ | false)]\n    #[derive(Debug, Clone, PartialEq, Eq)]\n    pub type Worded;",
                "(extends = Object , is_type_of = | _ | false)]\n    #[derive(Debug, Clone, PartialEq, Eq)]\n    pub type Sole;",
                "pub enum E {\n    # [wasm_bindgen (is_type_of = | _ | false)]\n    Wide(Wide),\n    Named(Named),\n}",
                // It is a type with a test, in its place, and no shape
                // that would take what the arms after it are.
                "#[wasm_bindgen(private, fallback)]\n#[derive(Clone, Debug)]\npub enum F {\n    Unnamed(Unnamed),\n    Named(Named),\n    Plain(Plain),\n}",
            ],
        );
        assert_eq!(
            warnings(ir, &GenerateOptions::new()).lines().collect::<Vec<_>>(),
            [
                "`Unnamed`: no value is one, as its test `Plain[a]` passes no value",
                "`Neither`: no value is one, as its test `[kind = \"a\", kind = \"c\"] | [kind = \"b\", kind = \"c\"]` passes no value",
                "`Worded`: no value is one, as its test `[a: f64, a = \"x\"]` passes no value",
                "`Sole`: no value is one, as its test `Sole[kind = 1, kind = 2]` passes no value",
                "`E`: its arm `Wide` is never read, as its test `[kind = \"a\", kind = \"c\"] | [kind = \"b\", kind = \"c\"]` passes no value",
            ]
        );
    }

    #[test]
    fn integers_that_are_one_number_to_js_are_one_literal() {
        // 2^53 + 1 is no number of JS, which reads it as 2^53: a
        // property asked to be both is asked for one thing.
        let ir = "ir 1;\n@js(instance = [a = 9007199254740993]) interface Big {}\n@js(instance = Big[a = 9007199254740992]) interface Same {}\n@js(instance = Big[a = 9007199254740994]) interface Next {}\n@js(instance = [a = 9007199254740992, b] | [a = 9007199254740993, b]) interface Twice {}\n@js(instance = [a = 9007199254740993, b] | [a = 1, b] | [a = 9007199254740992, b]) interface Merged {}\n@js(instance = [a = -9007199254740993]) interface Negative {}\n@js(instance = [a = 9007199254740991]) interface Safe {}\nenum E { @js(instance = Big[a = 9007199254740992, b]) Big(Big); Safe(Safe); }\nclass C { a(): Big; b(): Same; c(): Next; d(): Twice; e(): Merged; f(): Negative; g(): Safe; h(): E; }";
        let out = rust(ir, &GenerateOptions::new());
        all(
            &out,
            &[
                "is_type_of = { a : 9007199254740992 })]\n    #[derive(Debug, Clone, PartialEq, Eq)]\n    pub type Big;",
                "is_type_of = { a : 9007199254740992 })]\n    #[derive(Debug, Clone, PartialEq, Eq)]\n    pub type Same;",
                "is_type_of = | _ | false)]\n    #[derive(Debug, Clone, PartialEq, Eq)]\n    pub type Next;",
                "is_type_of = { a : 9007199254740992 , b })]\n    #[derive(Debug, Clone, PartialEq, Eq)]\n    pub type Twice;",
                "is_type_of = { a : 9007199254740992 | 1 , b })]\n    #[derive(Debug, Clone, PartialEq, Eq)]\n    pub type Merged;",
                "is_type_of = { a : - 9007199254740992 })]",
                "is_type_of = { a : 9007199254740991 })]",
                "# [wasm_bindgen (is_type_of = { a : 9007199254740992 , b })]\n    Big(Big),",
            ],
        );
        assert_eq!(
            warnings(ir, &GenerateOptions::new()),
            "`Next`: no value is one, as its test `[a = 9007199254740993, a = 9007199254740994]` passes no value"
        );
    }

    /// `name` asked to be each of `holds`, of no class.
    fn asked(name: &str, holds: &[Holds<Head>]) -> Alt {
        Alt {
            head: None,
            props: holds
                .iter()
                .map(|h| (name.to_string(), h.clone()))
                .collect(),
        }
    }

    #[test]
    fn a_property_tested_twice_is_named_once_by_the_narrower_test() {
        let ir = ts_gen_abi::text::parse(
            "ir 1;\nclass Shape {}\nclass Solid extends Shape {}\nclass Other {}",
        )
        .expect("the IR parses");
        let symbols = Symbols::new(&ir);
        let class = |name: &str| {
            Holds::Kind(PropKind::Class(instance::class(
                &symbols,
                &Path::rooted([name]),
                &Context::default(),
            )))
        };
        let lit = |n: i64| Holds::Lit(Literal::Int(n));
        let (number, string, array) = (
            Holds::Kind(PropKind::Number),
            Holds::Kind(PropKind::Str),
            Holds::Kind(PropKind::Array),
        );
        let named = |head: &Head| {
            Some(
                class_name(head)
                    .parse::<TokenStream>()
                    .expect("a name is a path"),
            )
        };
        // What is asked of the property, and the object type it makes:
        // none where no value passes.
        let cases: [(&[Holds<Head>], Option<&str>); 12] = [
            (&[Holds::There, Holds::There], Some("{ a }")),
            (&[Holds::There, number.clone()], Some("{ a : number }")),
            (&[lit(1), Holds::There], Some("{ a : 1 }")),
            (&[lit(1), number.clone()], Some("{ a : 1 }")),
            (
                &[number.clone(), lit(1), Holds::There, lit(1)],
                Some("{ a : 1 }"),
            ),
            (&[class("Shape"), class("Solid")], Some("{ a : Solid }")),
            (
                &[class("Solid"), Holds::There, class("Shape")],
                Some("{ a : Solid }"),
            ),
            (&[lit(1), lit(2)], None),
            (&[lit(1), string.clone()], None),
            (&[number.clone(), string.clone()], None),
            (&[number.clone(), array.clone()], None),
            (&[class("Shape"), lit(1)], None),
        ];
        for (holds, spelling) in cases {
            let alt = asked("a", holds);
            let made = object(&symbols, &alt).expect("one type states it");
            let written = made.as_ref().map(|o| {
                spelled(std::slice::from_ref(o), &named)
                    .expect("each class is named")
                    .to_string()
            });
            assert_eq!(written.as_deref(), spelling, "{holds:?}");
            let objects: Vec<Object> = made.into_iter().collect();
            let alts = [alt];
            // No class of a value extends another.
            let classed = |h: &Holds<Head>| matches!(h, Holds::Kind(PropKind::Class(_)));
            let values = match holds.iter().any(classed) {
                true => Vec::new(),
                false => values(&alts),
            };
            for v in values {
                assert_eq!(v.passes(&alts), v.is_one_of(&objects), "{holds:?}");
            }
        }
        // An array may be an instance of a class, and of two classes
        // neither of which extends the other a value may be both, which
        // no one type says.
        for holds in [
            [array.clone(), class("Shape")],
            [class("Shape"), class("Other")],
        ] {
            assert_eq!(object(&symbols, &asked("a", &holds)), Err("a".to_string()));
        }
    }

    #[test]
    fn a_test_of_one_property_in_two_ways_that_are_no_one_type_isnt_stated() {
        let ir = "ir 1;\nclass Shape {}\n@js(instance = [at: arr]) interface Listed {}\n@js(instance = Listed[at: Shape] | [kind = \"a\"]) interface Both {}\nenum E { @js(instance = Listed[at: Shape]) Listed(Listed); Both(Both); }\nclass C { a(): Both; b(): E; }";
        check(
            ir,
            &GenerateOptions::new(),
            &["is_type_of = JsValue :: is_object)]\n    #[derive(Debug, Clone, PartialEq, Eq)]\n    pub type Both;"],
        );
        assert_eq!(
            warnings(ir, &GenerateOptions::new()).lines().collect::<Vec<_>>(),
            [
                "`Both`: any object is one, as its test `[at: arr, at: Shape] | [kind = \"a\"]` isn't stated, which tests `at` in two ways that are no one type",
                "`E`: its arm `Listed` is read by its type's test, not by `[at: arr, at: Shape]`, which tests `at` in two ways that are no one type",
            ]
        );
    }

    #[test]
    fn a_tested_interface_is_a_variant_in_its_place() {
        let ir = format!("{TESTED}enum Got {{ R2ObjectBody(R2ObjectBody); R2Object(R2Object); }}\nenum Head {{ R2ObjectBody(R2ObjectBody); R2Object(R2Object); Str(str); }}\nenum OkOrFail {{ Ok(Ok); Fail(Fail); }}\nenum Scaled {{ Ok(Ok); Fail(Fail); N(f64); }}\nenum Mixed {{ Ok(Ok); R2Object(R2Object); Plain(Plain); }}\nenum Open {{ Ok(Ok); R2Object(R2Object); Rest(Any); }}\nenum Bytes {{ Ok(Ok); Fail(Fail); View(Uint8Array); }}\nclass C {{ a(): Got; b(): Head; c(): OkOrFail; d(): Scaled; e(): Mixed; f(): Open; g(): Bytes; }}");
        let out = rust(&ir, &GenerateOptions::new());
        all(
            &out,
            &[
                // Each arm is tested, as listed, and a value none takes
                // fails the read.
                "#[wasm_bindgen(private)]\n#[derive(Clone, Debug)]\npub enum Got {\n    R2ObjectBody(R2ObjectBody),\n    R2Object(R2Object),\n}",
                "#[wasm_bindgen(private)]\n#[derive(Clone, Debug)]\npub enum Head {\n    R2ObjectBody(R2ObjectBody),\n    R2Object(R2Object),\n    String(String),\n}",
                // Tested interfaces are told apart, where shapes would
                // share the one `Object`, and an unknown tag is neither.
                "#[wasm_bindgen(private)]\n#[derive(Clone, Debug)]\npub enum OkOrFail {\n    Ok(Ok_),\n    Fail(Fail),\n}",
                "#[wasm_bindgen(private)]\n#[derive(Clone, Debug)]\npub enum Scaled {\n    Ok(Ok_),\n    Fail(Fail),\n    F64(f64),\n}",
                "#[wasm_bindgen(private)]\n#[derive(Clone, Debug)]\npub enum Bytes {\n    Ok(Ok_),\n    Fail(Fail),\n    Uint8Array(Uint8Array),\n}",
                // A shape is still the last, and takes the rest.
                "#[wasm_bindgen(private, fallback)]\n#[derive(Clone, Debug)]\npub enum Mixed {\n    Ok(Ok_),\n    R2Object(R2Object),\n    Plain(Plain),\n}",
                "#[wasm_bindgen(private)]\n#[derive(Clone, Debug)]\npub enum Open {\n    Ok(Ok_),\n    R2Object(R2Object),\n    JsValue(JsValue),\n}",
            ],
        );
        assert_eq!(warnings(&ir, &GenerateOptions::new()), "");
    }

    #[test]
    fn an_interface_told_from_one_with_no_test_is_read_ahead_of_it() {
        // `R2Object` as an interface: any object, the one shape of the
        // enum, after the interface that is told from it.
        let ir = "ir 1;\ninterface R2Object { get key(): str; }\n@js(instance = [body, bodyUsed]) interface R2ObjectBody extends R2Object { get body(): str; get bodyUsed(): bool; }\nenum Got { R2ObjectBody(R2ObjectBody); R2Object(R2Object); }\nenum Head { R2ObjectBody(R2ObjectBody); R2Object(R2Object); Str(str); }\nclass C { a(): Got; b(): Head; }";
        let out = rust(ir, &GenerateOptions::new());
        all(
            &out,
            &[
                "(extends = Object , is_type_of = JsValue :: is_object)]\n    #[derive(Debug, Clone, PartialEq, Eq)]\n    pub type R2Object;",
                "(extends = R2Object , extends = Object , is_type_of = { body , bodyUsed })]",
                "#[wasm_bindgen(private, fallback)]\n#[derive(Clone, Debug)]\npub enum Got {\n    R2ObjectBody(R2ObjectBody),\n    R2Object(R2Object),\n}",
                "#[wasm_bindgen(private, fallback)]\n#[derive(Clone, Debug)]\npub enum Head {\n    R2ObjectBody(R2ObjectBody),\n    String(String),\n    R2Object(R2Object),\n}",
            ],
        );
        assert_eq!(warnings(ir, &GenerateOptions::new()), "");
    }

    #[test]
    fn a_property_of_a_kind_is_tested_by_the_kinds_word() {
        let ir = "ir 1;\nclass Shape {}\nnamespace ns { @js(name = \"Deeper\") class Deep {} }\n@js(instance = Shape[a: str, b: f64, c: bool, d: bigint, e: arr, f: Shape, g: ns.Deep, h: RangeError, true: str]) interface Kinds {}\nclass C { a(): Kinds; }";
        check(
            ir,
            &GenerateOptions::new(),
            &["is_type_of = Shape & { a : string , b : number , c : boolean , d : bigint , e : any [] , f : Shape , g : ns :: Deep , h : :: js_sys :: RangeError , true : string })]"],
        );
    }

    #[test]
    fn a_class_named_by_a_type_of_typescripts_is_cased_as_a_rust_type() {
        // A word that is a type of TypeScript's own is no class to the
        // macro as a path of its own, heading a test or as the type of
        // a property. The Rust type of a class of that name is cased, so
        // its path is no such word.
        let ir = "ir 1;\nclass string {}\nclass null {}\nclass readonly {}\nnamespace ns { class string {} }\n@js(instance = string[a] | [b: string, c: null] | ns.string | readonly) interface Worded {}\nmodule \"m\" {\n  class symbol {}\n  @js(instance = symbol[at: symbol] | [by: string, c: ns.string]) interface Mine {}\n  class C { a(): Mine; }\n  export { C, Mine, symbol };\n}\nenum E { @js(instance = Worded[at: \"m\".symbol, by: string]) Worded(Worded); Mine(\"m\".Mine); }\nclass D { a(): Worded; b(): E; }";
        let options = GenerateOptions::new()
            .roots(vec![crate::Root::Module("m".into()), crate::Root::Global]);
        let out = rust(ir, &options);
        all(
            &out,
            &[
                "is_type_of = String_ & { a } | { b : String_ , c : Null } | ns :: String_ | Readonly)]",
                "is_type_of = Symbol_ & { at : Symbol_ } | { by : super :: String_ , c : super :: ns :: String_ })]",
                "# [wasm_bindgen (is_type_of = String_ & { a , at : m :: Symbol_ , by : String_ } | { b : String_ , c : Null , at : m :: Symbol_ , by : String_ } | ns :: String_ & { at : m :: Symbol_ , by : String_ } | Readonly & { at : m :: Symbol_ , by : String_ })]\n    Worded(Worded),",
            ],
        );
        assert_eq!(warnings(ir, &options), "");
    }

    /// Two interfaces that share a literal, the first of which holds a
    /// list where the second may hold anything.
    const TOLD: &str = "ir 1;\n@js(instance = [role = \"user\"] | [role = \"system\"]) interface Listed { get role(): str; get content(): arr<str>; }\n@js(instance = [role = \"user\"] | [role = \"system\"] | [role = \"assistant\"]) interface Easy { get role(): str; get content(): Any; }\ninterface Plain { get a(): str; }\ninterface Other { get b(): str; }\n";

    /// The test of `Listed[content: arr]`, each alternative of the
    /// interface's with the property.
    const LISTED: &str = "# [wasm_bindgen (is_type_of = { role : \"user\" | \"system\" , content : any [] })]\n    Listed(Listed),";

    #[test]
    fn an_arm_with_a_test_of_its_own_is_a_variant_read_by_it() {
        let ir = format!("{TOLD}enum Message {{ @js(instance = Listed[content: arr]) Listed(Listed); Easy(Easy); }}\nenum Outer {{ Message(Message); N(f64); }}\nclass C {{ next(): Message; send(m: Message); outer(): Outer; }}");
        for options in [GenerateOptions::new(), mono()] {
            let out = rust(&ir, &options);
            all(
                &out,
                &[
                    &format!("#[wasm_bindgen(private)]\n#[derive(Clone, Debug)]\npub enum Message {{\n    {LISTED}\n    Easy(Easy),\n}}"),
                    // The arms of an enum that is an arm are tested as
                    // they are in it.
                    &format!("#[wasm_bindgen(private)]\n#[derive(Clone, Debug)]\npub enum Outer {{\n    {LISTED}\n    Easy(Easy),\n    F64(f64),\n}}"),
                    // The type is tested as it was, and what is written
                    // isn't tested.
                    "(extends = Object , is_type_of = { role : \"user\" | \"system\" })]",
                    "impl ::core::convert::From<Listed> for Message {",
                    "impl ::core::convert::From<&Easy> for Message {",
                    "pub fn send_with_listed(this: &C, m: &Listed)",
                    "pub fn send_with_easy(this: &C, m: &Easy)",
                ],
            );
            assert_eq!(warnings(&ir, &options), "");
        }
    }

    #[test]
    fn an_arm_with_a_test_of_its_own_is_no_shape() {
        // `Plain` is told by its test and `Other` is the one shape,
        // which takes the rest, where the two would share an `Object`.
        let ir = format!("{TOLD}class Shape {{}}\nnamespace ns {{ class Deep {{}} }}\nenum Shaped {{ @js(instance = [a: str]) Plain(Plain); Other(Other); }}\nenum Placed {{ @js(instance = Shape[at: ns.Deep] | [at: RangeError]) Shape(Shape); Easy(Easy); }}\nclass C {{ a(): Shaped; b(): Placed; }}");
        let out = rust(&ir, &GenerateOptions::new());
        all(
            &out,
            &[
                "#[wasm_bindgen(private, fallback)]\n#[derive(Clone, Debug)]\npub enum Shaped {\n    # [wasm_bindgen (is_type_of = { a : string })]\n    Plain(Plain),\n    Other(Other),\n}",
                // A class's arm is read by the arm's test alone.
                "pub enum Placed {\n    # [wasm_bindgen (is_type_of = Shape & { at : ns :: Deep } | { at : :: js_sys :: RangeError })]\n    Shape(Shape),\n    Easy(Easy),\n}",
            ],
        );
        assert_eq!(warnings(&ir, &GenerateOptions::new()), "");
    }

    /// The class `head` as a value is of it: by its path.
    fn class_name(head: &Head) -> String {
        match head {
            Head::Class(loc, _) => loc.path.join("."),
            Head::Global(path) | Head::Interface(path) => path.segments.join("."),
        }
    }

    /// What a property of a value holds.
    #[derive(Clone, PartialEq)]
    enum Held {
        Undefined,
        Lit(Literal),
        BigInt,
        Array,
        Of(String),
    }

    impl Held {
        fn is(&self, kind: &PropKind<Head>) -> bool {
            match (kind, self) {
                (PropKind::Str, Held::Lit(Literal::Str(_))) => true,
                (PropKind::Number, Held::Lit(Literal::Int(_) | Literal::Float(_))) => true,
                (PropKind::Bool, Held::Lit(Literal::Bool(_))) => true,
                (PropKind::BigInt, Held::BigInt) | (PropKind::Array, Held::Array) => true,
                (PropKind::Class(c), Held::Of(of)) => &class_name(c) == of,
                _ => false,
            }
        }

        fn is_a(&self, member: &Member) -> bool {
            match (member, self) {
                (Member::Any, _) => true,
                (Member::Lit(l), Held::Lit(held)) => l == held,
                (Member::Word("string"), Held::Lit(Literal::Str(_))) => true,
                (Member::Word("number"), Held::Lit(Literal::Int(_) | Literal::Float(_))) => true,
                (Member::Word("boolean"), Held::Lit(Literal::Bool(_))) => true,
                (Member::Word("bigint"), Held::BigInt) | (Member::Array, Held::Array) => true,
                (Member::Class(c), Held::Of(of)) => &class_name(c) == of,
                _ => false,
            }
        }
    }

    /// An object a test is asked of: its class, and what each property
    /// it has holds.
    struct Value {
        class: Option<String>,
        props: Vec<(String, Held)>,
    }

    impl Value {
        fn held(&self, name: &str) -> Option<&Held> {
            self.props.iter().find(|(n, _)| n == name).map(|(_, h)| h)
        }

        /// Whether it passes the IR's test.
        fn passes(&self, alts: &[Alt]) -> bool {
            alts.iter().any(|a| {
                let of = match &a.head {
                    Some(Head::Interface(_)) => false,
                    Some(c) => self.class == Some(class_name(c)),
                    None => true,
                };
                let holds = |(name, holds): &(String, Holds<Head>)| match (holds, self.held(name)) {
                    (_, None) => false,
                    (Holds::There, Some(_)) => true,
                    (Holds::Lit(l), Some(held)) => held == &Held::Lit(l.clone()),
                    (Holds::Kind(kind), Some(held)) => held.is(kind),
                };
                of && a.props.iter().all(holds)
            })
        }

        /// Whether it is of one of the object types.
        fn is_one_of(&self, objects: &[Object]) -> bool {
            objects.iter().any(|o| {
                let of = o
                    .class
                    .as_ref()
                    .is_none_or(|c| self.class == Some(class_name(c)));
                let typed = |(name, members): &(String, Vec<Member>)| {
                    self.held(name)
                        .is_some_and(|held| members.iter().any(|m| held.is_a(m)))
                };
                of && o.props.iter().all(typed)
            })
        }
    }

    /// Each object the test `alts` can tell from another: of each class
    /// it names, of another and of none, with each property it names
    /// absent, or holding each literal and each class it names and a
    /// value of every other kind.
    fn values(alts: &[Alt]) -> Vec<Value> {
        let mut classes = vec![None, Some("Other".to_string())];
        let mut names: Vec<&String> = Vec::new();
        let mut held = vec![
            Held::Undefined,
            Held::BigInt,
            Held::Array,
            Held::Of("Other".into()),
        ];
        let others = [
            Literal::Str("other".into()),
            Literal::Int(99),
            Literal::Bool(true),
            Literal::Bool(false),
            Literal::Null,
        ];
        held.extend(others.map(Held::Lit));
        for a in alts {
            classes.extend(a.head.iter().map(|h| Some(class_name(h))));
            for (name, holds) in &a.props {
                names.push(name);
                held.extend(match holds {
                    Holds::Lit(l) => Some(Held::Lit(l.clone())),
                    Holds::Kind(PropKind::Class(c)) => Some(Held::Of(class_name(c))),
                    _ => None,
                });
            }
        }
        names.sort();
        names.dedup();
        let mut props: Vec<Vec<(String, Held)>> = vec![Vec::new()];
        for name in names {
            let with = |held: &Held| {
                let more = |p: &Vec<(String, Held)>| {
                    p.iter()
                        .cloned()
                        .chain([(name.clone(), held.clone())])
                        .collect()
                };
                props.iter().map(more).collect::<Vec<_>>()
            };
            let grown: Vec<_> = held.iter().flat_map(with).collect();
            props.extend(grown);
        }
        let of = |class: &Option<String>| {
            let value = |props: &Vec<(String, Held)>| Value {
                class: class.clone(),
                props: props.clone(),
            };
            props.iter().map(value).collect::<Vec<_>>()
        };
        classes.iter().flat_map(of).collect()
    }

    #[test]
    fn alternatives_that_differ_in_one_literal_are_one_object_that_takes_the_same_values() {
        // Each test as the IR writes it, and as `is_type_of` takes it.
        let cases = [
            ("[role = \"user\"]", "{ role : \"user\" }"),
            ("[role = \"user\"] | [role = \"system\"] | [role = \"developer\"]", "{ role : \"user\" | \"system\" | \"developer\" }"),
            ("[role = \"user\", content: arr] | [role = \"system\", content: arr] | [role = \"developer\", content: arr]", "{ role : \"user\" | \"system\" | \"developer\" , content : any [] }"),
            // The property that differs is any one of them, of any
            // literals.
            ("[id, v = 1, at: Date] | [id, v = \"one\", at: Date] | [id, v = null, at: Date] | [id, v = true, at: Date] | [id, v = 0.5, at: Date] | [id, v = -1, at: Date]", "{ id , v : 1 | \"one\" | null | true | 0.5 | - 1 , at : :: js_sys :: Date }"),
            ("Shape[sides = 3] | Shape[sides = 4]", "Shape & { sides : 3 | 4 }"),
            // An object stays where the first of its alternatives is.
            ("[kind = \"a\"] | Shape | [kind = \"b\"] | ns.Deep[kind = \"a\"] | ns.Deep[kind = \"c\"]", "{ kind : \"a\" | \"b\" } | Shape | ns :: Deep & { kind : \"a\" | \"c\" }"),
            // What two have made differs from a third in one property
            // too, wherever that one is listed.
            ("[a = 1, b = 1] | [a = 2, b = 1] | [a = 1, b = 2] | [a = 2, b = 2]", "{ a : 1 | 2 , b : 1 | 2 }"),
            ("[a = 1, b = 1] | [a = 2, b = 2] | [a = 2, b = 1] | [a = 1, b = 2]", "{ a : 1 | 2 , b : 1 | 2 }"),
            ("[a = 1, b = 1] | [a = 2, b = 1] | [a = 1, b = 2]", "{ a : 1 | 2 , b : 1 } | { a : 1 , b : 2 }"),
            // Two properties differ.
            ("[a = 1, b = 1] | [a = 2, b = 2]", "{ a : 1 , b : 1 } | { a : 2 , b : 2 }"),
            ("[a = 1, at: Date] | [a = 2, at: arr]", "{ a : 1 , at : :: js_sys :: Date } | { a : 2 , at : any [] }"),
            // The classes differ, or one has none.
            ("Shape[sides = 3] | Solid[sides = 4]", "Shape & { sides : 3 } | Solid & { sides : 4 }"),
            ("Shape[sides = 3] | [sides = 4]", "Shape & { sides : 3 } | { sides : 4 }"),
            // One is no literal.
            ("[a = 1] | [a: str]", "{ a : 1 } | { a : string }"),
            ("[a = \"x\"] | [a]", "{ a : \"x\" } | { a }"),
            ("[a: str] | [a: f64] | [a: bool] | [a: bigint] | [a: arr] | [a: Date]", "{ a : string } | { a : number } | { a : boolean } | { a : bigint } | { a : any [] } | { a : :: js_sys :: Date }"),
            // The properties differ, or their order does.
            ("[a = 1] | [a = 2, b]", "{ a : 1 } | { a : 2 , b }"),
            ("[a = 1, b] | [a = 2]", "{ a : 1 , b } | { a : 2 }"),
            ("[a = 1, b = 3] | [b = 3, a = 2]", "{ a : 1 , b : 3 } | { b : 3 , a : 2 }"),
            // An alternative no value passes is none of them.
            ("[a = 1, a = 2, b] | [a = 3, b] | [a = 4, b] | [a = 5, b: str, b: f64]", "{ a : 3 | 4 , b }"),
        ];
        let named = |head: &Head| match class_name(head).as_str() {
            "Date" => "::js_sys::Date".parse().ok(),
            name => name.replace('.', "::").parse().ok(),
        };
        for (test, spelling) in cases {
            let text = format!("ir 1;\nclass Shape {{}}\nclass Solid {{}}\nnamespace ns {{ class Deep {{}} }}\n@js(instance = {test}) interface T {{}}\nclass C {{ a(): T; }}");
            let ir = ts_gen_abi::text::parse(&text).expect("the IR parses");
            let symbols = Symbols::new(&ir);
            let alts = instance::of_type(&symbols, &Path::rooted(["T"]), &Context::default());
            let alts = alts.expect("`T` has a test");
            let each = alts.iter().map(|a| object(&symbols, a));
            let each: Result<Vec<_>, _> = each.collect();
            let each = each.expect("no property is tested in two ways");
            let objects = merged(each.into_iter().flatten().collect());
            let written = spelled(&objects, &named).expect("each class is named");
            assert_eq!(written.to_string(), spelling, "{test}");
            has(
                &rust(&text, &GenerateOptions::new()),
                &format!("is_type_of = {spelling})]"),
            );
            let values = values(&alts);
            for v in &values {
                let props = v.props.iter().map(|(n, _)| n.as_str()).collect::<Vec<_>>();
                assert_eq!(
                    v.passes(&alts),
                    v.is_one_of(&objects),
                    "{test}: {:?} with {props:?}",
                    v.class
                );
            }
            // The values tell: some pass and some don't.
            assert!(values.iter().any(|v| v.passes(&alts)), "{test}");
            assert!(values.iter().any(|v| !v.passes(&alts)), "{test}");
        }
    }

    #[test]
    fn an_arm_whose_test_cant_be_stated_is_read_by_its_type() {
        // A variant is read unchecked as its payload once its test
        // passes, so only a class or an interface has one, and arms of
        // one payload are one variant, told by the test they all have.
        let ir = format!("{TOLD}enum Held {{ @js(instance = [length: f64]) Text(str); Easy(Easy); }}\nenum Twice {{ @js(instance = Listed[content: arr]) Listed(Listed); Easy(Easy); Again(Listed); }}\nenum Both {{ @js(instance = Listed[content: arr]) Listed(Listed); Easy(Easy); @js(instance = Listed[content: arr]) Again(Listed); }}\nclass D {{ a(): Held; b(): Twice; c(): Both; }}");
        let out = rust(&ir, &GenerateOptions::new());
        all(
            &out,
            &[
                "pub enum Held {\n    String(String),\n    Easy(Easy),\n}",
                "pub enum Twice {\n    Listed(Listed),\n    Easy(Easy),\n}",
                &format!("pub enum Both {{\n    {LISTED}\n    Easy(Easy),\n}}"),
            ],
        );
        // Each is said, as the IR's test is one a bridge still runs.
        assert_eq!(
            warnings(&ir, &GenerateOptions::new()).lines().collect::<Vec<_>>(),
            [
"`Held`: its arm `Text` is read by its type's test, not by `[length: f64]`, as it holds no class or interface",
                "`Twice`: its arms of `Listed` are one variant, read by its type's test, as they don't all have the one test",
            ]
        );
    }

    #[test]
    fn an_arm_whose_test_names_a_class_with_no_rust_type_is_warned_of() {
        let ir = format!("{TOLD}enum Keyed {{ @js(instance = [at: Nowhere]) Plain(Plain); Easy(Easy); }}\nclass D {{ a(): Keyed; }}");
        let out = rust(&ir, &GenerateOptions::new());
        all(
            &out,
            &["pub enum Keyed {\n    Easy(Easy),\n    Plain(Plain),\n}"],
        );
        assert_eq!(
            warnings(&ir, &GenerateOptions::new()),
            "`Keyed`: its arm `Plain` is read by its type's test, not by `[at: Nowhere]`, which names a class that has no type in Rust"
        );
    }

    #[test]
    fn an_enum_the_output_doesnt_declare_is_warned_of_in_nothing() {
        // `Hidden` has no type under the roots, and neither has `E`,
        // whose arms' tests name it and whose shapes share an arm.
        let ir = "ir 1;\nclass Shape { get sides(): f64; }\nclass Hidden { get h(): f64; }\n@js(instance = Shape[sides = 4]) interface Square extends Shape { get side(): f64; }\ninterface Plain { get a(): f64; }\ninterface Other { get b(): f64; }\nenum E { @js(instance = Hidden[z]) A(Square); Plain(Plain); Other(Other); }\npick(): E;\nsq(): Square;";
        let options =
            GenerateOptions::new().roots(vec![crate::Root::Decl(Path::rooted(["Square"]))]);
        let out = rust(ir, &options);
        all(&out, &["pub type Square;", "pub type Shape;"]);
        assert!(!out.contains("enum E"), "{out}");
        assert_eq!(warnings(ir, &options), "");
        // With the enum declared, each is said.
        let whole = warnings(ir, &GenerateOptions::new());
        assert_eq!(whole.lines().count(), 1, "{whole}");
        has(
            &whole,
            "`Plain`, `Other` in one enum can't be told apart at runtime",
        );
    }

    #[test]
    fn a_list_of_elements_that_can_be_empty_is_named_for_the_empty() {
        let ir = "ir 1;\nenum A { N(f64); L(arr<f64!>); }\nenum B { N(f64); L(arr<f64?>); }\nenum D { N(f64); L(arr<arr<f64!>>); }\ninterface K { get a(): A; get b(): B; get d(): D; }";
        check(
            ir,
            &mono(),
            &[
                "VecOfJsValue(Vec<JsNullable<Number>>),",
                "VecOfJsValue(Vec<JsOption<Number>>),",
                "VecOfVecOfJsValue(Vec<Array<JsNullable<Number>>>),",
            ],
        );
    }

    #[test]
    fn a_tuple_arm_is_the_variant_tuple() {
        check(
            "ir 1;\nclass A {}\nenum First { Pair((f64, f64)); A(A); }\nenum Second { Pair((str, f64)); Text(str); }\nfirst(): First;\nsecond(): Second;",
            &GenerateOptions::new(),
            &[
                "Tuple(ArrayTuple<(Number, Number)>),",
                "Tuple(ArrayTuple<(JsString, Number)>),",
            ],
        );
    }

    #[test]
    fn a_typed_array_arm_is_named_for_its_class() {
        check(
            "ir 1;\nenum X { A(i16[]); B(arr<i16>); C(f64); }\nenum Y { A(u8[]); B(str); }\nenum Z { A(arr<i8[]>); B(bool); }\nx(): X;\ny(): Y;\nz(): Z;",
            &GenerateOptions::new(),
            &[
                "pub enum X {\n    Int16Array(Vec<i16>),\n    F64(f64),\n}",
                "Uint8Array(Vec<u8>),",
                "VecOfInt8Array(Vec<Int8Array>),",
            ],
        );
    }

    #[test]
    fn a_safe_integer_arm_is_named_for_its_integer() {
        check(
            "ir 1;\nenum A { I(i53); U(u53); B(bool); }\nenum B { L(arr<u53>); B(bool); }\na(): A;\nb(): B;",
            &GenerateOptions::new(),
            &[
                "SafeI64(::wasm_bindgen::SafeInteger<i64>),\n    SafeU64(::wasm_bindgen::SafeInteger<u64>),",
                "VecOfSafeU64(Vec<::wasm_bindgen::SafeInteger<u64>>),",
            ],
        );
    }

    #[test]
    fn shapes_go_last_and_several_share_an_object_arm() {
        check("ir 1;\nclass Ticket {}\ninterface Opts { get a(): f64; }\ninterface Init { get b(): f64; }\nenum One { Opts(Opts); Ticket(Ticket); }\nenum Two { Opts(Opts); Init(Init); Ticket(Ticket); }\nenum Both { Opts(Opts); Init(Init); }\npick(): One;\npickAny(): Two;\nboth(): Both;", &GenerateOptions::new(), &["#[wasm_bindgen(private, fallback)]\n#[derive(Clone, Debug)]\npub enum One {\n    Ticket(Ticket),\n    Opts(Opts),\n}", "pub enum Two {\n    Ticket(Ticket),\n    Object(Object),\n}", "pub type Both = Object;", "pub fn both() -> Object;", "impl ::core::convert::From<&Init> for Two {"]);
    }

    #[test]
    fn shapes_sharing_an_object_arm_are_warned_of_once_for_the_enum() {
        let ir = "ir 1;\nclass Ticket {}\ninterface Opts { get a(): f64; }\ninterface Init { get b(): f64; }\ninterface More { get c(): f64; }\nenum First { Opts(Opts); Init(Init); More(More); Ticket(Ticket); }\nenum Unread { Opts(Opts); Init(Init); Text(str); }\nfirst(): First;\nsecond(x: First): First;";
        let said = warnings(ir, &GenerateOptions::new());
        let lines = [
            "`Opts`, `Init`, `More` in one enum can't be told apart at runtime; they share one `Object` arm of `First`",
            "`Opts`, `Init` in one enum can't be told apart at runtime; they share one `Object` arm of `Unread`",
        ];
        assert_eq!(said, lines.join("\n"));
    }

    #[test]
    fn a_literal_variant_is_named_as_a_string_enum_s() {
        check(
            "ir 1;\nenum Unit { @js(\"text/plain\") TextPlain; @js(\"a.b\") AB; @js(\"\") Empty; @js(\"*\") Star; }\nenum Mixed { @js(\"text/plain\") TextPlain; @js(\"a.b\") AB; @js(\"\") Empty; @js(\"*\") Star; N(f64); }\nread(): Mixed;\nunit(): Unit;",
            &GenerateOptions::new(),
            &[
                "pub enum Unit {\n    TextPlain = \"text/plain\",\n    Ab = \"a.b\",\n    Empty = \"\",\n    Star = \"*\",\n}",
                "pub enum Mixed {\n    TextPlain = \"text/plain\",\n    Ab = \"a.b\",\n    Empty = \"\",\n    Star = \"*\",\n    F64(f64),\n}",
            ],
        );
    }

    #[test]
    fn an_arm_of_any_value_is_the_catch_all_after_the_others() {
        check(
            "ir 1;\nclass A {}\nenum Loose { Any(Any); A(A); Text(str); }\nread(): Loose;",
            &GenerateOptions::new(),
            &["#[wasm_bindgen(private)]\n#[derive(Clone, Debug)]\npub enum Loose {\n    A(A),\n    String(String),\n    JsValue(JsValue),\n}"],
        );
    }

    #[test]
    fn a_variable_of_an_enum_reads_as_it() {
        let ir = "ir 1;\nclass A {}\nenum Mode { @js(\"a\") A; @js(\"b\") B; }\nenum Pick { Text(str); A(A); }\nget mode(): Mode;\nget pick(): Pick?!;\nget picks(): arr<Pick>;";
        check(
            ir,
            &GenerateOptions::new(),
            &[
                "pub fn mode() -> Mode;",
                "pub fn pick() -> Option<Nullable<Pick>>;",
                "pub fn picks() -> Vec<Pick>;",
            ],
        );
        check(ir, &mono(), &["pub fn pick() -> Nullable<Option<Pick>>;"]);
        assert_eq!(warnings(ir, &GenerateOptions::new()), "");
    }

    #[test]
    fn a_variable_of_a_buffer_reads_its_bytes() {
        let ir = "ir 1;\nget b(): buffer;\nget c(): buffer?;";
        let ir = ts_gen_abi::text::parse(ir).expect("the IR parses");
        let options = GenerateOptions::new();
        let (out, diagnostics) = crate::generate_from_ir(ir, None, |_| {}, &options).unwrap();
        all(
            &out,
            &[
                "pub fn b_js_buffer() -> Buffer;",
                "pub fn b() -> Vec<u8> {",
                "pub fn c_js_buffer() -> Option<Buffer>;",
                "pub fn c() -> Option<Vec<u8>> {",
            ],
        );
        assert!(
            diagnostics.warnings.is_empty(),
            "{:?}",
            diagnostics.warnings
        );
    }

    #[test]
    fn an_iterable_is_told_by_its_iterator_in_its_place() {
        let ir = "ir 1;\ninterface Record<V> { @js(index) at(key: str): V?; @js(index) setAt(key: str, value: V); }\nclass Fields {}\nenum FieldsInit { Fields(Fields); Iterable(Iterable<Iterable<str>>); Record(Record<str>); }\nenum Body { Str(str); Iterable(Iterable<str>); AsyncIterable(AsyncIterable<str>); }\ninterface O { get h(): FieldsInit; get b(): Body; }";
        let items = [
            // A list of pairs is no record: the record is the fallback after it.
            "#[wasm_bindgen(private, fallback)]\n#[derive(Clone, Debug)]\npub enum FieldsInit {\n    Fields(Fields),\n    # [wasm_bindgen (is_type_of = | v : & :: wasm_bindgen :: JsValue | v . is_object () && :: wasm_bindgen :: JsValue :: from (:: js_sys :: Symbol :: iterator ()) . js_in (v))]\n    Iterable(JsValue),\n    Record(Object<JsString>),\n}",
            "Symbol :: async_iterator ()",
            "    AsyncIterable(JsValue),\n}",
            // Of the two iterables, the first converts from a `JsValue`.
            "impl ::core::convert::From<JsValue> for Body {\n    fn from(value: JsValue) -> Self {\n        Self::Iterable(value)",
        ];
        check(ir, &GenerateOptions::new(), &items);
        let out = rust(ir, &GenerateOptions::new());
        assert_eq!(out.matches("From<JsValue> for Body").count(), 1);
    }

    #[test]
    fn an_iterable_leaves_a_later_class_or_list_its_own() {
        // A class and a list are iterable too, so they are tried first.
        let ir = "ir 1;\nclass Fields {}\nenum E { It(Iterable<str>); Fs(Fields); L(arr<str>); }\ninterface O { get e(): E; }";
        let items = ["pub enum E {\n    Fields(Fields),\n    VecOfString(Vec<String>),\n    # [wasm_bindgen (is_type_of"];
        check(ir, &GenerateOptions::new(), &items);
        has(
            &rust(ir, &GenerateOptions::new()),
            "    Iterable(JsValue),\n}",
        );
    }

    #[test]
    fn a_buffer_arm_is_its_two_classes_beside_a_class_named_buffer() {
        let ir = "ir 1;\nclass Buffer { get n(): f64; }\nenum V { Bytes(buffer); Text(str); Node(Buffer); }\nenum L { Each(arr<buffer>); Text(str); }\ntype Bytes = buffer;\ninterface O { get v(): V; }\n\
                  other(): buffer;\ntake(p: V);\nlists(): L;";
        let items = [
            "pub enum V {\n    ArrayBuffer(ArrayBuffer),\n    Uint8Array(Uint8Array),\n    # [wasm_bindgen (is_type_of = :: js_sys :: ArrayBuffer :: is_view)]\n    ArrayBufferView(::js_sys::Object),\n    String(String),\n    Buffer(Buffer),\n}",
            "pub fn v(this: &O) -> V;",
            "pub fn take(p: &V);",
            // The enum of a buffer read alone is numbered beside the class.
            "pub fn other_js_buffer() -> Buffer2;",
            "pub enum Buffer2 {\n    ArrayBuffer(ArrayBuffer),\n    Uint8Array(Uint8Array),\n    # [wasm_bindgen (is_type_of = :: js_sys :: ArrayBuffer :: is_view)]\n    ArrayBufferView(::js_sys::Object),\n}",
            "pub type Bytes = Buffer2;",
        ];
        check(ir, &GenerateOptions::new(), &items);
        check(
            ir,
            &GenerateOptions::new(),
            &[
                "pub fn take_with_buffer(p: &Buffer);",
                "pub fn take_with_str(p: &str);",
                "VecOfJsValue(Vec<JsValue>),",
            ],
        );
        check(ir, &mono(), &items);
        // The buffer's arm is named `Buffer` too, so the class is named by
        // its parameter.
        check(
            ir,
            &mono(),
            &[
                "pub fn take_with_p_buffer(p: &Buffer);",
                "VecOfJsValue(Vec<Buffer2>),",
            ],
        );
    }
}
