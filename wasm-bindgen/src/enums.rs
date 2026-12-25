//! Declared enums: the Rust enum of each, and the functions its statics
//! are.
//!
//! wasm-bindgen has an enum of literal values, one of 32-bit numbers and
//! one of payloads, told apart as a value is read. An enum whose arms,
//! its bases' among them, are all strings or literals of more than one
//! kind, or all numbers that fit, is the first or the second, and one
//! with a payload the third, where each arm is one type Rust binds.
//! Literals of one primitive that are no strings are that primitive:
//! numbers that don't fit a number, and booleans a boolean. Any other
//! is any value, a throws enum among them.
//!
//! An enum of payloads is read as itself, borrowed as an argument, held
//! by a list, and converts `From` each Rust type that gives a payload.

use std::collections::HashMap;

use proc_macro2::TokenStream;
use quote::{quote, ToTokens};
use ts_gen_abi::enums::{self, EnumRef, Flat, FlatArm, Shape};
use ts_gen_abi::ir::{Decl, Enum, JsEntries, Literal, MemberKind, Scalar, Type, TypeRef};
use ts_gen_abi::resolve::{Context, Location, TypeDecl};
use ts_gen_abi::union;

use crate::decls::{overloads, Mod};
use crate::names::{cased, ident, js_namespace_attr, At};
use crate::naming::Kind;
use crate::types::{Pos, Unbound};
use crate::unions::{Arms, Tested, Variant};
use crate::Gen;

/// The enums being read as their arms.
#[derive(Default)]
pub(crate) struct Readings {
    /// Those being read, which one of them holding another reads as any
    /// value.
    held: Vec<Location>,
    /// What each read from no other is, by its lib.
    read: HashMap<(Location, Option<usize>), Result<Vec<Type>, Unread>>,
    /// The one type each read from no other is, where it is one.
    sole: HashMap<(Location, Option<usize>), Option<Type>>,
}

/// Why an enum has an arm no binding states: the reason its one type has
/// no binding, or none for an arm that isn't one type.
type Unread = Option<Unbound>;

/// Whether `flat`'s arms have a string, a number and a boolean among
/// their literals.
fn kinds(flat: &Flat<'_>) -> [bool; 3] {
    let literals = || {
        flat.arms
            .iter()
            .filter_map(|a| a.arm.meta.attrs.js.literal())
    };
    let has = |kind: fn(&Literal) -> bool| literals().any(kind);
    [
        has(|l| matches!(l, Literal::Str(_))),
        has(|l| matches!(l, Literal::Int(_) | Literal::Float(_))),
        has(|l| matches!(l, Literal::Bool(_))),
    ]
}

/// Whether `flat`'s arms have a literal and each is a string.
fn strings(flat: &Flat<'_>) -> bool {
    kinds(flat) == [true, false, false]
}

/// Whether wasm-bindgen has an enum of the literals of `flat`'s arms:
/// strings alone, or literals of more than one kind, where a boolean or
/// a number stands beside another.
fn literals(flat: &Flat<'_>) -> bool {
    strings(flat) || kinds(flat).iter().filter(|k| **k).count() > 1
}

/// The number each arm of `flat` crosses as, where each is one: a
/// carrier enum's values, or the literals of an enum of integers alone.
fn numbers(flat: &Flat<'_>) -> Option<Vec<i64>> {
    if let Shape::Carrier(_) = flat.shape {
        return Some(flat.arms.iter().map(|a| a.value).collect());
    }
    let int = |a: &FlatArm<'_>| match a.arm.meta.attrs.js.literal() {
        Some(Literal::Int(n)) if a.arm.payload.is_empty() => Some(*n),
        _ => None,
    };
    match flat.shape {
        Shape::Unit => flat.arms.iter().map(int).collect(),
        _ => None,
    }
}

/// The variant of each arm of `flat` and the constant of each alias: its
/// name cased as an arm, and two cased as one numbered, so `BGRA` is
/// `Bgra` and a `Bgra` after it `Bgra2`.
fn variant_names(flat: &Flat<'_>) -> (Vec<syn::Ident>, Vec<syn::Ident>) {
    let mut used = std::collections::HashSet::new();
    let mut name = |name: &str| {
        let name = cased(Kind::Arm, name);
        if used.insert(name.to_string()) {
            return name;
        }
        let mut numbered = (2..).map(|n| format!("{name}{n}"));
        ident(&numbered.find(|n| used.insert(n.clone())).unwrap())
    };
    let arms = flat.arms.iter().map(|a| name(&a.arm.name)).collect();
    (
        arms,
        flat.aliases.iter().map(|(a, _)| name(&a.name)).collect(),
    )
}

/// The value of a variant of the literal `l`.
pub(crate) fn literal_value(l: &Literal) -> Option<TokenStream> {
    Some(match l {
        Literal::Str(s) => quote! { #s },
        Literal::Bool(b) => quote! { #b },
        Literal::Int(n) => proc_macro2::Literal::i64_unsuffixed(*n).into_token_stream(),
        Literal::Float(n) => proc_macro2::Literal::f64_unsuffixed(n.0).into_token_stream(),
        Literal::Null => return None,
    })
}

/// Whether one of `numbers` is negative.
fn signed(numbers: &[i64]) -> bool {
    numbers.iter().any(|n| *n < 0)
}

/// Whether `numbers` fit the `i32` or `u32` a Rust enum of them has.
fn fit(numbers: &[i64]) -> bool {
    match signed(numbers) {
        true => numbers.iter().all(|n| i32::try_from(*n).is_ok()),
        false => numbers.iter().all(|n| u32::try_from(*n).is_ok()),
    }
}

impl<'a> Gen<'a> {
    /// The arms of the enum `e`, declared at `loc` by the IR or by the
    /// lib `lib`, where Rust declares it.
    fn unit_enum(&self, loc: &Location, lib: Option<usize>, e: &'a Enum) -> Option<Flat<'_>> {
        let this = EnumRef {
            loc: Some(loc.clone()),
            lib,
            decl: e,
        };
        let flat = enums::flatten(&self.symbols, this).ok()?;
        match flat.shape {
            Shape::Unit if literals(&flat) => Some(flat),
            Shape::Payload => None,
            Shape::Unit | Shape::Carrier(_) => numbers(&flat).filter(|n| fit(n)).map(|_| flat),
        }
    }

    /// The primitive that carries each value of the enum `e` of `loc`,
    /// where Rust declares it: a number, a string, or any value for
    /// literals of more than one kind.
    pub(crate) fn carried(&self, loc: &Location, lib: Option<usize>, e: &'a Enum) -> Option<Type> {
        let flat = self.unit_enum(loc, lib, e)?;
        Some(match (numbers(&flat), strings(&flat)) {
            (Some(_), _) => Type::Scalar(Scalar::F64),
            (None, true) => Type::Str,
            (None, false) => Type::Any,
        })
    }

    /// The statics of the enum `e` of `at`, which are the functions and
    /// constants of a module of its name, as a namespace's are.
    pub(crate) fn statics(&self, e: &'a Enum, at: &At<'a>, root: &mut Mod) {
        let Some(held) = self.surface.ty(&at.loc(&e.name)) else {
            return;
        };
        let statics = e.members.iter().filter(|m| held.keeps(m));
        let inner = at.inside(&e.name);
        for set in overloads(statics) {
            match set[0].kind {
                MemberKind::Const(..) => self.constants(set[0], &inner, root),
                _ => self.functions(&set, &inner, root),
            }
        }
    }

    /// The enum of `items` the namespace `name` merges with.
    pub(crate) fn merged(items: &'a [Decl], name: &str) -> Option<&'a Enum> {
        items.iter().find_map(|d| match d {
            Decl::Enum(e) if e.name == name => Some(e),
            _ => None,
        })
    }

    /// A numeric or string enum: each arm with a value a variant, its
    /// bases' first, and each arm that repeats another's a constant of
    /// that variant. Nothing for an enum Rust declares no type for.
    pub(crate) fn enumeration(&self, e: &'a Enum, at: &At<'_>) -> TokenStream {
        let loc = at.loc(&e.name);
        let id = self.type_ident(&loc);
        self.enum_named(e, &loc, None, &id, &self.js_namespace(at), at)
    }

    /// [`Gen::enumeration`] of the enum `e` at `loc`, the IR's own or
    /// the lib `lib`'s, declared in `at` under the name `id`. `js` is
    /// the JS namespace that holds it.
    fn enum_named(
        &self,
        e: &'a Enum,
        loc: &Location,
        lib: Option<usize>,
        id: &syn::Ident,
        js: &[String],
        at: &At<'_>,
    ) -> TokenStream {
        let Some(flat) = self.unit_enum(loc, lib, e) else {
            return self.payload_enum(e, loc, lib, id, at);
        };
        // The enum standing for one literal as a type argument reads as
        // the enum only under mono.
        let lone = lib.is_none() && e.arms.len() == 1 && self.literals.contains(loc);
        if lone && !self.options.experimental_generic_mono {
            return TokenStream::new();
        }
        let values = numbers(&flat);
        let numbers = values.is_some();
        let signed = values.as_deref().is_some_and(signed);
        // A string enum's arms are only their values, and state no doc.
        let doc = |meta: &ts_gen_abi::ir::Meta| match numbers {
            true => crate::callables::doc_then_deprecated(meta, true),
            false => quote! {},
        };
        let mut attrs = vec![quote! { private }];
        if numbers {
            attrs.extend(js_namespace_attr(js));
        }
        let (names, aliases) = variant_names(&flat);
        let arms = flat.arms.iter().enumerate().filter_map(|(i, a)| {
            let name = &names[i];
            let doc = doc(&a.arm.meta);
            let value = values.as_ref().map(|v| v[i]);
            let value = match (value, signed) {
                (Some(n), true) => proc_macro2::Literal::i32_suffixed(n as i32).into_token_stream(),
                (Some(n), false) => {
                    proc_macro2::Literal::u32_suffixed(n as u32).into_token_stream()
                }
                // A unit `@fallback` has no value to be a variant of.
                (None, _) => literal_value(a.arm.meta.attrs.js.literal()?)?,
            };
            Some(quote! { #doc #name = #value })
        });
        let consts = flat
            .aliases
            .iter()
            .zip(&aliases)
            .map(|((alias, of), name)| {
                let of = &names[*of];
                // A constant is no variant of the macro's.
                let doc = numbers.then(|| crate::callables::doc(&alias.meta.doc));
                let deprecated = self.deprecated(&alias.meta);
                quote! {
                    #doc
                    #deprecated
                    #[allow(non_upper_case_globals)]
                    pub const #name: #id = #id::#of;
                }
            });
        let consts: Vec<TokenStream> = consts.collect();
        let consts = (!consts.is_empty()).then(|| quote! { impl #id { #(#consts)* } });
        let repr = match (numbers, signed) {
            (false, _) => quote! {},
            (true, true) => quote! { #[repr(i32)] },
            (true, false) => quote! { #[repr(u32)] },
        };
        // A lib's deprecation is its crate's to state.
        let enum_doc = crate::callables::doc_then_deprecated(&e.meta, lib.is_none());
        quote! {
            #enum_doc
            #[wasm_bindgen(#(#attrs),*)]
            #[derive(Debug, Clone, Copy, PartialEq, Eq)]
            #repr
            pub enum #id {
                #(#arms),*
            }
            #consts
        }
    }
}

impl<'a> Gen<'a> {
    /// The enum of payloads `e`, declared at `loc` under the name `id`:
    /// a variant for each arm a read tells apart, and an alias of the
    /// one type where a read tells none apart. Nothing for one with an
    /// arm no binding states.
    fn payload_enum(
        &self,
        e: &'a Enum,
        loc: &Location,
        lib: Option<usize>,
        id: &syn::Ident,
        at: &At<'_>,
    ) -> TokenStream {
        let Some(variants) = self.payload_variants(loc, lib, e, at) else {
            return TokenStream::new();
        };
        self.warn_merged(&id.to_string(), &variants);
        if let [Variant {
            payload: Some(one), ..
        }] = &variants.variants[..]
        {
            // A lib's deprecation is its crate's to state.
            let deprecated = self.deprecated(&e.meta).filter(|_| lib.is_none());
            let doc = crate::callables::doc(&e.meta.doc);
            return quote! { #doc #deprecated pub type #id = #one; };
        }
        // The macro converts the enum, so it says so in its doc.
        let doc = crate::callables::doc_then_deprecated(&e.meta, lib.is_none());
        let item = self.enum_item(id, &variants, &None);
        let conversions = conversions(id, &variants);
        quote! { #doc #item #conversions }
    }

    /// The variants of the enum of payloads `e` at `loc`, each payload
    /// and each class of a test as `at` names it.
    fn payload_variants(
        &self,
        loc: &Location,
        lib: Option<usize>,
        e: &'a Enum,
        at: &At<'_>,
    ) -> Option<Arms> {
        let arms = self.tested_arms(loc, lib, e, at)?;
        // It holds any value where it holds itself.
        self.reading.borrow_mut().held.push(loc.clone());
        let mut flat = Vec::new();
        self.flat_arms(arms, &mut flat, at);
        let variants = self.declared_arms(&flat, at);
        self.reading.borrow_mut().held.pop();
        variants.ok()
    }

    /// The one type every arm of the enum of payloads `e` at `loc` is in
    /// Rust, which the enum is then an alias of: readable from any
    /// context.
    pub(crate) fn sole_arm(&self, loc: &Location, lib: Option<usize>, e: &'a Enum) -> Option<Type> {
        let key = (loc.clone(), lib);
        if let Some(sole) = self.reading.borrow().sole.get(&key) {
            return sole.clone();
        }
        let whole = self.reading.borrow().held.is_empty();
        let variants = self.payload_variants(loc, lib, e, &At::default());
        let sole = match variants.as_ref().map(|v| &v.variants[..]) {
            Some(
                [Variant {
                    ty,
                    payload: Some(_),
                    ..
                }],
            ) => Some(ty.clone()),
            _ => None,
        };
        if whole {
            self.reading.borrow_mut().sole.insert(key, sole.clone());
        }
        sole
    }

    /// The enums of a lib that the output names and no crate declares
    /// ([`Gen::lib_enum`]), each declared as one of the IR's own is.
    pub(crate) fn lib_enums(&self) -> TokenStream {
        let mut items = Vec::new();
        // Declaring one may name another.
        for i in 0.. {
            let Some((loc, lib, name)) = self.unions.borrow().libs.get(i).cloned() else {
                break;
            };
            let found = self
                .symbols
                .resolve_decl(&loc.absolute(), &Context::default());
            let Some((_, TypeDecl::Enum(e))) = found else {
                continue;
            };
            let js = self.symbols.js_path(None, &loc.path[..loc.path.len() - 1]);
            items.push(self.enum_named(e, &loc, Some(lib), &ident(&name), &js, &At::default()));
        }
        quote! { #(#items)* }
    }

    /// `arms` with each that is an enum of payloads as its own arms, as
    /// JS tests them: among the others, so a class of a later arm is read
    /// before a shape of an earlier one. An enum being read stays an arm.
    /// The test of an arm of theirs is written at `at`, as theirs are.
    fn flat_arms(&self, arms: Vec<Tested>, out: &mut Vec<Tested>, at: &At<'_>) {
        let text = |t: &Option<TokenStream>| t.as_ref().map(|t| t.to_string());
        for (arm, test) in arms {
            let nested = match &arm {
                Type::Named(r) => self.unit_less(r, &Context::default()),
                _ => None,
            };
            let nested = nested.filter(|(loc, _)| !self.reading_enum(loc));
            let Some((loc, e)) = nested else {
                // An arm told another way is another arm of the type.
                let same = |(a, t): &Tested| *a == arm && text(t) == text(&test);
                if !out.iter().any(same) {
                    out.push((arm, test));
                }
                continue;
            };
            match self.tested_arms(&loc, e.lib, e.decl, at) {
                Some(inner) => {
                    self.reading.borrow_mut().held.push(loc);
                    self.flat_arms(inner, out, at);
                    self.reading.borrow_mut().held.pop();
                }
                None => out.push((arm, None)),
            }
        }
    }

    /// The arms of the enum `e` at `loc` ([`Gen::payload_arms`]), each
    /// with the test of its own it is told by, written at `at`
    /// ([`Gen::arm_test`]): an arm for each test the arms of one type
    /// have.
    fn tested_arms(
        &self,
        loc: &Location,
        lib: Option<usize>,
        e: &'a Enum,
        at: &At<'_>,
    ) -> Option<Vec<Tested>> {
        let arms = self.payload_arms(loc, lib, e)?;
        let this = EnumRef {
            loc: Some(loc.clone()),
            lib,
            decl: e,
        };
        let flat = enums::flatten(&self.symbols, this).ok()?;
        let tests: Vec<Tested> = flat
            .arms
            .iter()
            .filter_map(|a| {
                let [t] = a.arm.payload.as_slice() else {
                    return None;
                };
                let t = self.symbols.absolute(t, &a.context(), &HashMap::new());
                Some((t, self.arm_test(a, at)))
            })
            .collect();
        let text = |t: &Option<TokenStream>| t.as_ref().map(|t| t.to_string());
        let tested = |arm: Type| {
            let mut of: Vec<Tested> = Vec::new();
            for (_, test) in tests.iter().filter(|(t, _)| *t == arm) {
                if !of.iter().any(|(_, t)| text(t) == text(test)) {
                    of.push((arm.clone(), test.clone()));
                }
            }
            match of.is_empty() {
                true => vec![(arm, None)],
                false => of,
            }
        };
        Some(arms.into_iter().flat_map(tested).collect())
    }

    /// A unit enum named `path` at `pos`: itself where it crosses as its
    /// value, and elsewhere the primitive `carried` that carries it, any
    /// value for literals of more than one kind.
    pub(crate) fn enum_at(
        &self,
        path: TokenStream,
        carried: &Type,
        cx: &Context<'_>,
        at: &At<'_>,
        pos: Pos,
    ) -> Result<TokenStream, Unbound> {
        let mono = self.options.experimental_generic_mono;
        let held = match pos {
            Pos::Ret | Pos::RetJs | Pos::Arg | Pos::Opt => true,
            // Literals of more than one kind have no primitive a list
            // of them is one of.
            Pos::Elem | Pos::ElemArg => mono || *carried == Type::Any,
            Pos::Param | Pos::ParamJs => mono,
            Pos::Inner | Pos::InnerArg => false,
        };
        if held {
            return Ok(path);
        }
        self.ty(carried, cx, at, pos)
    }

    /// The enum `r` names in `cx`, where it is no unit enum.
    fn unit_less(&self, r: &TypeRef, cx: &Context<'_>) -> Option<(Location, EnumRef<'a>)> {
        let (loc, TypeDecl::Enum(decl)) = self.symbols.resolve_decl(&r.path, cx)? else {
            return None;
        };
        let lib = self.symbols.lib_of(&r.path, cx);
        if self.unit_enum(&loc, lib, decl).is_some() || self.lib_whole(&loc, lib.is_some()) {
            return None;
        }
        let this = EnumRef {
            loc: Some(loc.clone()),
            lib,
            decl,
        };
        Some((loc, this))
    }

    /// What the arms of the enum `this` at `loc` each stand for, its
    /// bases' first: a literal, a number or a payload's type, readable
    /// from any context. An arm of several payloads, or of none and no
    /// literal, or of a type Rust has none for, is none a binding states.
    fn arms_of(&self, loc: &Location, this: EnumRef<'a>) -> Result<Vec<Type>, Unread> {
        if self.reading_enum(loc) {
            return Ok(Vec::new());
        }
        let key = (loc.clone(), this.lib);
        if let Some(read) = self.reading.borrow().read.get(&key) {
            return read.clone();
        }
        let whole = self.reading.borrow().held.is_empty();
        self.reading.borrow_mut().held.push(loc.clone());
        let read = self.stated_arms(this);
        self.reading.borrow_mut().held.pop();
        if whole {
            self.reading.borrow_mut().read.insert(key, read.clone());
        }
        read
    }

    fn stated_arms(&self, this: EnumRef<'a>) -> Result<Vec<Type>, Unread> {
        let flat = enums::flatten(&self.symbols, this).map_err(|_| None)?;
        let numbers = matches!(flat.shape, Shape::Carrier(_));
        let payloads = matches!(flat.shape, Shape::Payload);
        let mut arms: Vec<Type> = Vec::new();
        for a in &flat.arms {
            let literal = a.arm.meta.attrs.js.literal();
            let arm = match &a.arm.payload[..] {
                [] if numbers => Type::Lit(Literal::Int(a.value)),
                // Among literals of its primitive alone, one that is no
                // string is a value of that primitive.
                [] => match literal.ok_or(None)? {
                    l @ Literal::Str(_) => Type::Lit(l.clone()),
                    l if payloads => Type::Lit(l.clone()),
                    l => ts_gen_abi::keyed::base(l),
                },
                [t] => {
                    let t = self.symbols.absolute(t, &a.context(), &HashMap::new());
                    let (cx, at) = (Context::default(), At::default());
                    self.binds(&t, &cx, &at, Pos::Ret).map_err(Some)?;
                    t
                }
                _ => return Err(None),
            };
            if !arms.contains(&arm) {
                arms.push(arm);
            }
        }
        Ok(arms)
    }

    /// Whether the enum at `loc` is being read: one that holds itself
    /// holds any value there.
    pub(crate) fn reading_enum(&self, loc: &Location) -> bool {
        self.reading.borrow().held.contains(loc)
    }

    /// The arms of the enum `e` at `loc`, one of payloads, where Rust
    /// declares it as the enum of them: each arm has a type. A throws
    /// enum is what a binding fails with, and no type of a value.
    pub(crate) fn payload_arms(
        &self,
        loc: &Location,
        lib: Option<usize>,
        e: &'a Enum,
    ) -> Option<Vec<Type>> {
        if crate::errors::throws_enum(e) {
            return None;
        }
        let this = EnumRef {
            loc: Some(loc.clone()),
            lib,
            decl: e,
        };
        let flat = enums::flatten(&self.symbols, this).ok()?;
        let this = EnumRef {
            loc: Some(loc.clone()),
            lib,
            decl: e,
        };
        match flat.shape {
            Shape::Payload => self.arms_of(loc, this).ok().filter(|a| !a.is_empty()),
            // Numbers that don't fit are a number, as a carrier's are.
            Shape::Unit if !literals(&flat) && numbers(&flat).is_none() => {
                self.arms_of(loc, this).ok()
            }
            Shape::Unit | Shape::Carrier(_) => None,
        }
    }

    /// Whether the enum `e` at `loc` is one of numbers Rust declares no
    /// enum for, which don't fit 32 bits.
    pub(crate) fn wide_enum(&self, loc: &Location, lib: Option<usize>, e: &'a Enum) -> bool {
        let this = EnumRef {
            loc: Some(loc.clone()),
            lib,
            decl: e,
        };
        let flat = enums::flatten(&self.symbols, this);
        flat.is_ok_and(|f| numbers(&f).is_some()) && self.unit_enum(loc, lib, e).is_none()
    }

    /// Whether the enum `e` at `loc` is one of numbers alone that Rust
    /// declares no enum for: ones that don't fit 32 bits, or that are no
    /// integers.
    pub(crate) fn number_enum(&self, loc: &Location, lib: Option<usize>, e: &'a Enum) -> bool {
        let this = EnumRef {
            loc: Some(loc.clone()),
            lib,
            decl: e,
        };
        let flat = enums::flatten(&self.symbols, this);
        let number = |a: &FlatArm<'_>| {
            let literal = a.arm.meta.attrs.js.literal();
            matches!(literal, Some(Literal::Int(_) | Literal::Float(_)))
        };
        flat.is_ok_and(|f| {
            let unit = f.shape == Shape::Unit && !f.arms.is_empty();
            numbers(&f).is_some() || unit && f.arms.iter().all(number)
        }) && self.unit_enum(loc, lib, e).is_none()
    }

    /// Whether `t`, written in `cx`, names an enum that is any value: one
    /// with an arm no binding states, or with no arm.
    pub(crate) fn any_enum(&self, t: &Type, cx: &Context<'_>) -> bool {
        let Type::Named(r) = t else {
            return false;
        };
        let named = self
            .unit_less(r, cx)
            .map(|(loc, this)| self.arms_of(&loc, this));
        matches!(named, Some(Err(_))) || matches!(named, Some(Ok(arms)) if arms.is_empty())
    }

    /// The enum that is no unit enum that `t`, written in `cx`, names
    /// through its aliases and under its empties.
    fn named_enum(&self, t: &Type, cx: &Context<'_>) -> Option<(Location, EnumRef<'a>)> {
        let (inner, ..) = self.symbols.empties(t, cx);
        match self.symbols.head(&inner, cx) {
            Type::Named(r) => self.unit_less(&r, cx),
            _ => None,
        }
    }

    /// Whether `t`, written in `cx`, names under its empties an enum
    /// with a value arm: a payload that is no fallback's. A parameter of
    /// one is a binding per arm, and a set of literals, open or closed,
    /// is one type.
    pub(crate) fn valued(&self, t: &Type, cx: &Context<'_>) -> bool {
        union::with_flat(&self.symbols, t, cx, union::valued).flatten() == Some(true)
    }

    /// The arms of the enum of payloads the type `t`, written in `cx`,
    /// names under its empties, as a union under them: read from any
    /// context.
    pub(crate) fn enum_union(&self, t: &Type, cx: &Context<'_>) -> Option<Type> {
        let (loc, this) = self.named_enum(t, cx)?;
        let arms = self.payload_arms(&loc, this.lib, this.decl)?;
        let (_, undefined, null) = self.symbols.empties(t, cx);
        let union = Type::Union(arms);
        Some(crate::unions::under_empties(union, undefined, null))
    }

    /// [`Gen::enum_union`] of an enum with a value arm: the union a
    /// parameter of `t` binds each arm of, however the enum is named. An
    /// enum of one literal is the union of it, so a parameter of one
    /// binds its constant.
    pub(crate) fn arm_union(&self, t: &Type, cx: &Context<'_>) -> Option<Type> {
        if let Some(l) = self.lone_literal(t, cx) {
            let (_, undefined, null) = self.symbols.empties(t, cx);
            let union = Type::Union(vec![Type::Lit(l)]);
            return Some(crate::unions::under_empties(union, undefined, null));
        }
        self.enum_union(t, cx).filter(|_| self.valued(t, cx))
    }

    /// The literal of the enum `t`, written in `cx`, names under its
    /// empties, where it has that one arm. A carrier enum's one value is
    /// no literal: it is the type its source declares.
    pub(crate) fn lone_literal(&self, t: &Type, cx: &Context<'_>) -> Option<Literal> {
        let (inner, ..) = self.symbols.empties(t, cx);
        let Type::Named(r) = self.symbols.head(&inner, cx) else {
            return None;
        };
        let (loc, TypeDecl::Enum(decl)) = self.symbols.resolve_decl(&r.path, cx)? else {
            return None;
        };
        let lib = self.symbols.lib_of(&r.path, cx);
        let this = EnumRef {
            loc: Some(loc),
            lib,
            decl,
        };
        let flat = enums::flatten(&self.symbols, this).ok()?;
        match (&flat.arms[..], flat.shape) {
            ([a], _) if !a.arm.payload.is_empty() || a.is_fallback() => None,
            (_, Shape::Carrier(_)) => None,
            ([a], _) => a.arm.meta.attrs.js.literal().cloned(),
            _ => None,
        }
    }
}

/// The Rust types the variant `v` of an enum converts from, each with
/// the expression making its payload of `value`: none for a literal.
fn sources(v: &Variant) -> Vec<(TokenStream, TokenStream)> {
    let Some(payload) = &v.payload else {
        return Vec::new();
    };
    // The `Object` of a view is only read: a view is written as itself.
    if v.name == "ArrayBufferView" {
        return Vec::new();
    }
    let string = quote! { ::std::string::String };
    let js = quote! { ::js_sys::JsString };
    match &v.ty {
        Type::Str | Type::StrBox => vec![
            (quote! { &str }, quote! { #string::from(value) }),
            (string.clone(), quote! { value }),
            (quote! { &#string }, quote! { value.clone() }),
            (js.clone(), quote! { #string::from(value) }),
            (quote! { &#js }, quote! { #string::from(value) }),
        ],
        Type::Scalar(_) | Type::ScalarBox(_) => vec![(payload.clone(), quote! { value })],
        // A class may bind a `clone` of its own, which a method call takes.
        _ => vec![
            (payload.clone(), quote! { value }),
            (
                quote! { &#payload },
                quote! { ::core::clone::Clone::clone(value) },
            ),
        ],
    }
}

/// `From` each source of each variant of `arms` for the enum `name`, and
/// each shape that shares its `Object` arm. Arms of one Rust payload are
/// one variant, so no two convert from one source.
fn conversions(name: &syn::Ident, arms: &Arms) -> TokenStream {
    let from = |source: TokenStream, variant: &syn::Ident, make: TokenStream| {
        quote! {
            impl ::core::convert::From<#source> for #name {
                fn from(value: #source) -> Self {
                    Self::#variant(#make)
                }
            }
        }
    };
    // Two iterables both hold `JsValue`: the first converts from it.
    let mut taken = std::collections::HashSet::new();
    let conversion = |v: &Variant| {
        let variant = ident(&v.name);
        let all: Vec<_> = sources(v)
            .into_iter()
            .filter(|(source, _)| taken.insert(source.to_string()))
            .map(|(source, make)| from(source, &variant, make))
            .collect();
        quote! { #(#all)* }
    };
    let all = arms.variants.iter().map(conversion);
    let object = ident("Object");
    let into = quote! { ::core::convert::Into::into };
    let shapes = arms
        .shapes
        .iter()
        .filter(|s| s.to_string() != "Object")
        .map(|shape| {
            let owned = from(shape.clone(), &object, quote! { #into(value) });
            let cloned = quote! { #into(::core::clone::Clone::clone(value)) };
            let borrowed = from(quote! { &#shape }, &object, cloned);
            quote! { #owned #borrowed }
        });
    quote! { #(#all)* #(#shapes)* }
}

#[cfg(test)]
mod tests {
    use crate::{rust, warnings, GenerateOptions};

    const PAYLOADS: &str = "class Foo {}\nclass Bar {}\nenum E { A(str); B(Foo); }\nenum Child extends E { C(Bar); }\nenum Wide: i64 { Big = 9223372036854775807; One = 1; }\nenum Mixed { @js(\"a\") A; B(f64); }\nenum Two { A(str, f64); B(Foo); }\n";

    fn said(ir: &str) -> String {
        warnings(&format!("ir 1;\n{PAYLOADS}{ir}"), &GenerateOptions::new())
    }

    #[test]
    fn an_enums_constant_is_in_the_module_of_its_statics() {
        let ir = "ir 1;\nenum NodeFilter {\n  @js(\"accept\") Accept;\n  static make(): NodeFilter;\n  /// Accepts.\n  static const FILTER_ACCEPT: f64 = 1;\n}\n\
            enum Typeless { A(str, f64); static const LIMIT: u8 = 2; }\n\
            enum Merged { @js(\"a\") A; static const ONE: u8 = 1; }\nnamespace Merged { const TWO: u8 = 2; }";
        let options = GenerateOptions::new();
        let out = rust(ir, &options);
        let flat = out.split_whitespace().collect::<Vec<_>>().join(" ");
        for item in [
            "pub fn make() -> super::NodeFilter; } #[doc = \" Accepts.\"] pub const FILTER_ACCEPT: f64 = 1.0; }",
            "pub mod typeless { #[allow(unused_imports)] use super::*; pub const LIMIT: u8 = 2; }",
            "pub mod merged { #[allow(unused_imports)] use super::*; pub const TWO: u8 = 2; pub const ONE: u8 = 1; }",
        ] {
            assert!(flat.contains(item), "no `{item}` in:\n{out}");
        }
        assert!(!out.contains("enum Typeless"), "{out}");
        assert_eq!(warnings(ir, &options), "");
    }

    #[test]
    fn an_enum_of_payloads_is_read_as_itself_and_borrowed_in_a_list() {
        let out = check(
            &format!("{PAYLOADS}m(x: arr<E>, y: Wide, z: arr<Mixed?>): Child;\nmaybe(x: Hd<E>): E?;\nget all(): arr<E>;\nclass Hd<V> {{}}"),
            &[
                "pub fn m(x: &[E], y: f64, z: &[JsValue]) -> Child;",
                "pub fn maybe<V: ::wasm_bindgen::JsGeneric>(x: &Hd<V>) -> Option<E>;",
                "pub enum E {\n    String(String),\n    Foo(Foo),\n}",
                "pub enum Child {\n    String(String),\n    Foo(Foo),\n    Bar(Bar),\n}",
                "pub enum Mixed {\n    A = \"a\",\n    F64(f64),\n}",
                "pub fn all() -> Vec<E>;",
            ],
        );
        assert!(!out.contains("enum Wide"), "{out}");
    }

    /// Literals of more than one kind are an enum of them, each arm a
    /// variant of its own literal, so neither `false` nor `7.5` can be
    /// written where the enum holds neither. Literals of one primitive
    /// that are no strings are that primitive.
    #[test]
    fn a_literal_that_is_no_string_is_a_variant_of_its_literal_beside_another_kind() {
        let ir = "interface Toggle {\n  @js(object = { mode = mode }) new(mode: ModeKind);\n  \
                  get mode(): ModeKind;\n  set mode(value: ModeKind);\n  \
                  get digits(): DigitsKind?;\n  set digits(value: DigitsKind);\n  \
                  get ratio(): RatioKind;\n  get each(): arr<ModeKind>;\n}\n\
                  enum ModeKind { @js(true) True; @js(\"x\") X; @js(\"y\") Y; }\n\
                  enum DigitsKind { @js(\"auto\") Auto; 0; 1; -1; }\n\
                  enum RatioKind { @js(false) False; 0.5; 2; }\n\
                  enum Flag { @js(true) True; @js(false) False; }\nflag(x: Flag): Flag;\n\
                  enum Ratio { 0.5; 1; }\nratio(x: Ratio): Ratio;";
        let out = check(
            ir,
            &[
                "#[derive(Debug, Clone, Copy, PartialEq, Eq)]\npub enum ModeKind {\n    True = true,\n    X = \"x\",\n    Y = \"y\",\n}",
                "pub enum DigitsKind {\n    Auto = \"auto\",\n    _0 = 0,\n    _1 = 1,\n    _Neg1 = -1,\n}",
                "pub enum RatioKind {\n    False = false,\n    _0_5 = 0.5,\n    _2 = 2,\n}",
                "pub fn mode(this: &Toggle) -> ModeKind;",
                "pub fn set_mode(this: &Toggle, val: ModeKind);",
                "pub fn digits(this: &Toggle) -> Option<DigitsKind>;",
                "pub fn set_digits(this: &Toggle, val: DigitsKind);",
                "pub fn new(mode: ModeKind) -> Toggle {",
                // No one primitive carries it, so a list holds the enum.
                "pub fn each(this: &Toggle) -> Vec<ModeKind>;",
                // Literals of one primitive are that primitive.
                "pub fn flag(x: bool) -> bool;",
                "pub fn ratio(x: f64) -> f64;",
            ],
        );
        for absent in [
            "set_mode_true",
            "enum Flag",
            "enum Ratio ",
            "Bool(bool)",
            "F64(f64)",
            "From<bool>",
            "From<f64>",
        ] {
            assert!(!out.contains(absent), "{absent}: {out}");
        }
    }

    /// A parameter binds the enum itself too where the program can hold
    /// one: `opt` reads `E`, where nothing reads `Mixed`.
    #[test]
    fn a_parameter_binds_each_arm_of_its_enum() {
        let out = check(
            &format!("{PAYLOADS}u(x: Child, y: Mixed);\nopt(x: E!, z: Mixed?): E?;"),
            &[
                "pub fn u(x: &str, y: f64);",
                "pub fn u_with_foo(x: &Foo, y: f64);",
                "pub fn u_with_bar(x: &Bar, y: f64);",
                "pub fn u_a(x: &str) {\n    __u_a(x, \"a\")\n}",
                // The enum a program holds keeps the bare name.
                "pub fn opt(x: &E, z: Option<f64>) -> Option<E>;",
                "pub fn opt_with_str(x: &str, z: Option<f64>) -> Option<E>;",
                "pub fn opt_with_foo(x: &Foo, z: Option<f64>) -> Option<E>;",
                "pub fn opt_with_null(z: Option<f64>) -> Option<E> {",
            ],
        );
        assert!(
            !out.contains("&Mixed") && !out.contains("u_with_child"),
            "{out}"
        );
    }

    /// A set of literals, closed or open, is one type: no arm of it is a
    /// value to bind.
    #[test]
    fn a_parameter_of_literals_alone_is_its_enum() {
        let ir = "enum S { @js(\"a\") A; @js(\"b\") B; }\nenum N: i32 { One = 1; Two = 2; }\n\
                  enum Open { @js(\"a\") A; @fallback Other(str); }\n\
                  interface I { m(s: S, n: N, o: Open); set s(value: S); set o(value: Open); }";
        let out = check(
            ir,
            &[
                "pub fn m(this: &I, s: S, n: N, o: &Open);",
                "pub fn set_s(this: &I, val: S);",
                "pub fn set_o(this: &I, val: &Open);",
            ],
        );
        assert!(!out.contains("_with_") && !out.contains("fn m_"), "{out}");
    }

    /// Literals of more than one kind are a unit enum in the IR, and one
    /// in Rust: no arm of it is bound apart.
    #[test]
    fn a_parameter_of_literals_of_more_than_one_kind_is_its_enum() {
        let ir = "enum ModeKind { @js(true) True; @js(\"x\") X; }\n\
                  enum Digits { @js(\"auto\") Auto; 0; 1; }\n\
                  interface I {\n  @js(object = { mode = mode }) new(mode: ModeKind);\n  \
                  m(mode: ModeKind, digits: Digits);\n  \
                  get mode(): ModeKind;\n  set mode(value: ModeKind);\n  \
                  get digits(): Digits?;\n  set digits(value: Digits);\n}";
        let out = check(
            ir,
            &[
                "pub enum ModeKind {\n    True = true,\n    X = \"x\",\n}",
                "pub fn m(this: &I, mode: ModeKind, digits: Digits);",
                "pub fn set_mode(this: &I, val: ModeKind);",
                "pub fn set_digits(this: &I, val: Digits);",
                "pub fn new(mode: ModeKind) -> I {",
                "pub fn digits(self, val: Digits) -> Self {",
            ],
        );
        for bound in [
            "_with_",
            "fn m_",
            "set_mode_",
            "set_digits_",
            "fn new_",
            "fn digits_",
        ] {
            assert!(!out.contains(bound), "{bound}: {out}");
        }
    }

    #[test]
    fn a_borrowed_payload_is_cloned_by_the_trait() {
        check(
            "class Req { clone(): Req throws; }\nenum Input { R(Req); S(str); }\nsend(x: Input);",
            &["fn from(value: &Req) -> Self {\n        Self::Req(::core::clone::Clone::clone(value))\n    }"],
        );
    }

    #[test]
    fn an_arm_that_is_an_enum_of_payloads_is_its_arms() {
        let ir = "class Zoned {}\nclass Day {}\ninterface ZF { get a(): str; }\ninterface DF { get b(): str; }\nenum Mode { @js(\"fast\") Fast; @js(\"slow\") Slow; }\nenum ZL { Zoned(Zoned); ZF(ZF); Str(str); }\nenum DL { Day(Day); Zoned(Zoned); DF(DF); Mode(Mode); }\nenum Rel { ZL(ZL); DL(DL); }\nrel(x: Rel): Rel;";
        let out = check(
            ir,
            &[
                "#[wasm_bindgen(private, fallback)]\n#[derive(Clone, Debug)]\npub enum Rel {\n    Zoned(Zoned),\n    String(String),\n    Day(Day),\n    Mode(Mode),\n    Object(Object),\n}",
                // A parameter of it binds each arm, and each arm of an
                // enum that is an arm, after that enum.
                "pub fn rel(x: &Rel) -> Rel;",
                "pub fn rel_with_zl(x: &Zl) -> Rel;",
                "pub fn rel_with_zoned(x: &Zoned) -> Rel;",
                "pub fn rel_with_str(x: &str) -> Rel;",
                "pub fn rel_with_dl(x: &Dl) -> Rel;",
                "pub fn rel_with_day(x: &Day) -> Rel;",
                "pub fn rel_with_mode(x: Mode) -> Rel;",
            ],
        );
        assert!(!out.contains("Zl(Zl)"), "{out}");
        assert!(out.contains("pub enum Zl {"), "{out}");
    }

    #[test]
    fn arms_no_crate_declares_are_the_one_catch_all() {
        let out = check(
            "enum Step { Y(IteratorYieldResult<f64>); R(IteratorReturnResult<Any>); S(str); }\nnext(): Step;",
            &["pub enum Step {\n    String(String),\n    JsValue(JsValue),\n}"],
        );
        assert!(!out.contains("From<IteratorYieldResult>"), "{out}");
    }

    #[test]
    fn an_enum_with_an_arm_that_is_no_one_type_is_any_value() {
        let out = check(
            &format!("{PAYLOADS}type Pair = (Two, E);\ntwo(x: Two, y: Two?, z: arr<Two?>): Two?;\npair(x: Pair);"),
            &[
                "pub fn two(x: &JsValue, y: Option<&JsValue>, z: &[JsValue]) -> JsValue;",
                "pub type Pair = ArrayTuple<(JsValue, JsValue)>;",
            ],
        );
        assert!(!out.contains("enum Two"), "{out}");
    }

    #[test]
    fn an_enum_whose_arms_are_one_type_is_that_type() {
        let ir = "interface S { get a(): f64; }\ninterface T { get b(): f64; }\nclass Hd<V> {}\n\
                  enum Either { S(S); T(T); }\nenum Wide { E(Either); N(f64); }\n\
                  read(): Either?;\nwrite(x: arr<Either>);\neach(x: Either);\nlist(): arr<Either>;\nheld(): Hd<Either>;\nwide(): Wide;";
        let out = check(
            ir,
            &[
                "pub type Either = Object;",
                "pub fn read() -> Option<Object>;",
                "pub fn write(x: &[Object]);",
                "pub fn each(x: &Object);",
                "pub fn each_with_s(x: &S);",
                "pub fn each_with_t(x: &T);",
                "pub fn list() -> Vec<Object>;",
                "pub fn held() -> Hd<Object>;",
                "pub enum Wide {\n    F64(f64),\n    Object(Object),\n}",
            ],
        );
        assert!(!out.contains("for Object"), "{out}");
    }

    #[test]
    fn an_enum_that_holds_itself_holds_any_value_there() {
        check(
            &format!("{PAYLOADS}enum Tree {{ Leaf(str); Fork(arr<Tree>); }}\nenum Loop {{ A(Loop); }}\ngrow(x: Tree): Tree?;\nturn(x: Loop?): Loop;"),
            &[
                "pub fn grow(x: &Tree) -> Option<Tree>;",
                "pub fn grow_with_str(x: &str) -> Option<Tree>;",
                "pub fn grow_with_slice(x: &[Tree]) -> Option<Tree>;",
                "pub enum Tree {\n    String(String),\n    VecOfTree(Vec<JsValue>),\n}",
                "pub fn turn(x: Option<&JsValue>) -> JsValue;",
                "pub type Loop = JsValue;",
            ],
        );
    }

    #[test]
    fn a_parameter_of_an_alias_of_an_enum_binds_each_arm() {
        let ir = "type Al = E;\ntype Opt = E?;\nal(x: Al);\nopt(x: Opt);\nall(x: arr<Al>);";
        let out = check(
            &format!("{PAYLOADS}{ir}"),
            &[
                "pub fn al(x: &E);",
                "pub fn al_with_str(x: &str);",
                "pub fn al_with_foo(x: &Foo);",
                "pub fn opt(x: Option<&E>);",
                "pub fn opt_with_str(x: Option<&str>);",
                "pub fn opt_with_foo(x: &Foo);",
            ],
        );
        assert!(out.contains("pub fn all(x: &["), "{out}");
    }

    /// Rust's bindings are named by Rust type, so arms of one type are one
    /// binding, where the IR derives no variant of them (IR.md §7).
    #[test]
    fn arms_of_one_type_are_one_binding() {
        let ir = "enum P { A(str); B(str); C(Foo); }\nclash(x: P);";
        let out = check(
            &format!("{PAYLOADS}{ir}"),
            &["pub fn clash(x: &str);", "pub fn clash_with_foo(x: &Foo);"],
        );
        assert_eq!(out.matches("pub fn clash").count(), 2, "{out}");
    }

    #[test]
    fn an_export_s_parameter_binds_each_arm() {
        check(
            &format!("{PAYLOADS}export class Ex {{ f(x: E); }}"),
            &[
                "pub fn f(this: &Ex, x: &E);",
                "pub fn f_with_str(this: &Ex, x: &str);",
                "pub fn f_with_foo(this: &Ex, x: &Foo);",
            ],
        );
    }

    #[test]
    fn a_callable_of_as_many_bindings_as_the_limit_binds_each_arm() {
        let classes: String = (0..13).map(|i| format!("class C{i} {{}}\n")).collect();
        let arms = |n: usize| (0..n).map(|i| format!("V{i}(C{i}); ")).collect::<String>();
        let ir = format!(
            "ir 1;\n{classes}enum E8 {{ {} }}\nenum E5 {{ {} }}\nenum E13 {{ {} }}\n\
             at(a: E8, b: E8);\nover(a: E5, b: E13);",
            arms(8),
            arms(5),
            arms(13)
        );
        let out = crate::rust(&ir, &GenerateOptions::new());
        assert_eq!(out.matches("pub fn at").count(), 64, "{out}");
        assert!(!out.contains("&E8"), "{out}");
        assert!(out.contains("pub fn over(a: &E5, b: &E13);"), "{out}");
        assert_eq!(out.matches("pub fn over").count(), 1, "{out}");
        let said = warnings(&ir, &GenerateOptions::new());
        let limit = "`over`: its parameters' arms expand to 65 bindings (above the 64-binding limit), so each enum is taken whole";
        assert_eq!(said, limit);
    }

    #[test]
    fn a_carrier_enum_of_one_member_is_its_type() {
        let ir =
            "ir 1;\nenum Color: i32 { Red = 0; }\nenum One { @js(\"a\") A; }\nf(c: Color, o: One);";
        let out = crate::rust(ir, &GenerateOptions::new());
        assert!(out.contains("pub fn f_a(c: Color)"), "{out}");
    }

    #[test]
    fn a_callable_past_the_limit_by_its_held_enums_binds_each_arm() {
        let classes: String = (0..4).map(|i| format!("class C{i} {{}}\n")).collect();
        let arms: String = (0..4).map(|i| format!("V{i}(C{i}); ")).collect();
        // 4 arms of three parameters are 64 bindings, and the enum whole
        // beside each, read by `get`, 125.
        let ir =
            format!("ir 1;\n{classes}enum E4 {{ {arms}}}\nget(): E4;\nat(a: E4, b: E4, c: E4);");
        let out = crate::rust(&ir, &GenerateOptions::new());
        assert_eq!(out.matches("pub fn at").count(), 64, "{out}");
        assert!(!out.contains("a: &E4"), "{out}");
        let said = warnings(&ir, &GenerateOptions::new());
        let limit = "`at`: its parameters' arms and their enums expand to 125 bindings (above the 64-binding limit), so no enum is taken whole beside its arms";
        assert_eq!(said, limit);
    }

    #[test]
    fn a_parameter_of_an_enum_with_an_arm_no_binding_states_is_any_value() {
        let ir = "enum Odd { A(Vec<i8>); B(Foo); }\ntwos(x: Two);\nfirst(x: Two, y: Vec<u8>);\nodd(x: Odd);\nthrown(x: Two): f64 throws E;";
        check(
            &format!("{PAYLOADS}{ir}"),
            &["pub fn twos(x: &JsValue);", "pub fn odd(x: &JsValue);"],
        );
        let reasons = [
            "`first`: no binding for the type `Vec<u8>`; skipped",
            "`thrown`: no binding for `throws E`, which isn't a throws enum; skipped",
        ];
        assert_eq!(said(ir), reasons.join("\n"));
    }

    #[test]
    fn a_throws_of_no_throws_enum_is_the_reason_after_the_result() {
        let ir = "result(): Vec<i8> throws Two;\nthrown(): buffer throws Two;";
        let said = said(ir);
        for reason in [
            "`result`: no binding for the type `Vec<i8>`; skipped",
            "`thrown`: no binding for `throws Two`, which isn't a throws enum; skipped",
        ] {
            assert!(said.contains(reason), "no `{reason}` in:\n{said}");
        }
        // Asking for the result leaves no enum of it behind.
        let out = rust(&format!("ir 1;\n{PAYLOADS}{ir}"), &GenerateOptions::new());
        assert!(!out.contains("enum Buffer"), "{out}");
    }

    #[test]
    fn an_enum_under_empties_is_a_list_element_under_mono() {
        let mono = GenerateOptions::new().experimental_generic_mono(true);
        let out = rust(
            "ir 1;\nenum N: i32 { A = 1; }\nenum S { @js(\"a\") A; @js(\"b\") B; }\nread(): arr<N?>;\nnull(): arr<S!>;\nboth(): arr<N?!>;\nwrite(x: arr<S?>, y: arr<N!>, z: arr<S?!>);",
            &mono,
        );
        for item in [
            "pub fn read() -> Vec<Option<N>>;",
            "pub fn null() -> Vec<Option<S>>;",
            "pub fn both() -> Vec<Nullable<Option<N>>>;",
            "pub fn write(x: &[Option<S>], y: &[Nullable<N>], z: &[Nullable<Option<S>>]);",
        ] {
            assert!(out.contains(item), "no `{item}` in:\n{out}");
        }
    }

    fn check(ir: &str, items: &[&str]) -> String {
        let out = rust(&format!("ir 1;\n{ir}"), &GenerateOptions::new());
        for item in items {
            assert!(out.contains(item), "no `{item}` in:\n{out}");
        }
        out
    }

    /// A lib's enum that no crate declares is the output's to declare:
    /// once, at the top level, as an enum of the IR's own is, and named
    /// bare from any module.
    #[test]
    fn a_lib_enum_no_crate_declares_is_declared_once_at_the_top_level() {
        let ir = "class C { style(s: Intl.NumberFormatOptionsStyle): Intl.NumberFormatOptionsStyle?; digits(d: Intl.DurationFormatOptionsFractionalDigits); prim(): DateToPrimitiveResult; take(p: DateToPrimitiveResult, c: arr<BigInt64ArrayCompareFn>); }\nnamespace N { again(s: Intl.NumberFormatOptionsStyle); }";
        let out = check(
            ir,
            &[
                "pub fn style(this: &C, s: NumberFormatOptionsStyle) -> Option<NumberFormatOptionsStyle>;",
                "pub fn digits(this: &C, d: DurationFormatOptionsFractionalDigits);",
                "pub fn prim(this: &C) -> DateToPrimitiveResult;",
                "pub fn take(this: &C, p: &DateToPrimitiveResult, c: &[BigInt64ArrayCompareFn]);",
                "pub fn take_with_str(this: &C, p: &str, c: &[BigInt64ArrayCompareFn]);",
                "pub fn take_with_f64(this: &C, p: f64, c: &[BigInt64ArrayCompareFn]);",
                "pub fn again(s: NumberFormatOptionsStyle);",
                "#[wasm_bindgen(private)]\n#[derive(Debug, Clone, Copy, PartialEq, Eq)]\npub enum NumberFormatOptionsStyle {\n    Decimal = \"decimal\",\n    Percent = \"percent\",\n    Currency = \"currency\",\n    Unit = \"unit\",\n}",
                "#[repr(u32)]\npub enum DurationFormatOptionsFractionalDigits {\n    _0 = 0u32,",
                "#[wasm_bindgen(private)]\n#[derive(Clone, Debug)]\npub enum DateToPrimitiveResult {\n    String(String),\n    F64(f64),\n}",
                "pub enum BigInt64ArrayCompareFn {\n    F64(f64),\n    BigInt(BigInt),\n}",
                "impl ::core::convert::From<f64> for DateToPrimitiveResult {",
            ],
        );
        for name in ["NumberFormatOptionsStyle", "DateToPrimitiveResult"] {
            assert_eq!(
                out.matches(&format!("pub enum {name} ")).count(),
                1,
                "{out}"
            );
        }
        assert!(!out.contains("JsValue as"), "{out}");
        let said = warnings(&format!("ir 1;\n{ir}"), &GenerateOptions::new());
        assert_eq!(said, "");
    }

    /// It is numbered where a type of the output has its name, at any
    /// depth, and one only an arm of the IR's enum names is declared too.
    #[test]
    fn a_lib_enum_is_named_apart_from_the_outputs_types() {
        check(
            "enum Mine { Style(Intl.NumberFormatOptionsStyle); Compare(BigInt64ArrayCompareFn); }\nf(a: Mine);\nnamespace N { class DurationFormatStyle {} g(p: Intl.DurationFormatStyle, q: DurationFormatStyle); }",
            &[
                "pub enum Mine {\n    NumberFormatOptionsStyle(NumberFormatOptionsStyle),\n    F64(f64),\n    BigInt(BigInt),\n}",
                "pub enum NumberFormatOptionsStyle {\n    Decimal = \"decimal\",",
                "pub fn g(p: DurationFormatStyle2, q: &DurationFormatStyle);",
                "pub enum DurationFormatStyle2 {\n    Long = \"long\",",
            ],
        );
    }

    #[test]
    fn an_enum_has_the_arms_of_its_bases_first() {
        check(
            "enum Base { @js(\"x\") X; Y = .X; }\nenum Child extends Base { @js(\"z\") Z = 5; @js(\"w\") W; Other = .Y; }\nuse(c: Child): Child;",
            &[
                "pub enum Child {\n    X = \"x\",\n    Z = \"z\",\n    W = \"w\",\n}",
                "impl Child {\n    #[allow(non_upper_case_globals)]\n    pub const Y: Child = Child::X;\n    #[allow(non_upper_case_globals)]\n    pub const Other: Child = Child::X;\n}",
                "pub fn use_(c: Child) -> Child;",
            ],
        );
    }

    #[test]
    fn numbers_of_any_carrier_that_fit_32_bits_are_an_enum() {
        check(
            "enum Small: i8 { /// Lowest\n Lo = -3; Hi = 100; Top = .Hi; }\nenum Wide: u64 { One = 1; }\nenum Wider extends Wide { Two = 2; }\nuse(s: Small, w: Wider): arr<Wider>;",
            &[
                "#[repr(i32)]\npub enum Small {\n    #[doc = \" Lowest\"]\n    Lo = -3i32,\n    Hi = 100i32,\n}",
                "pub const Top: Small = Small::Hi;",
                "#[repr(u32)]\npub enum Wider {\n    One = 1u32,\n    Two = 2u32,\n}",
                "pub fn use_(s: Small, w: Wider) -> Vec<f64>;",
            ],
        );
    }

    #[test]
    fn integer_literals_that_fit_32_bits_are_an_enum_and_other_numbers_alone_a_number() {
        let out = check(
            "enum Level { 0; 1; }\n\
             enum Step { @js(-1) Back; @js(1) On; }\n\
             enum Wide { @js(1) One; @js(5000000000) Big; }\n\
             enum Ratio { @js(0.5) Half; @js(1) One; }\n\
             use(l: Level, s: Step, w: Wide, r: Ratio);",
            &[
                "#[repr(u32)]\npub enum Level {\n    _0 = 0u32,\n    _1 = 1u32,\n}",
                "#[repr(i32)]\npub enum Step {\n    Back = -1i32,\n    On = 1i32,\n}",
                "pub type Ratio = f64;",
                "pub fn use_(l: Level, s: Step, w: f64, r: f64);",
            ],
        );
        assert!(!out.contains("Wide"), "{out}");
    }

    /// Number literals beside every other number are an open set, as
    /// string literals beside every other string are: the enum of them,
    /// each literal a variant and the rest its payload's.
    #[test]
    fn an_open_set_of_numbers_is_its_enum() {
        check(
            "enum Status { 200; 404; @fallback Other(F64); }\n\
             enum Width { @js(\"auto\") Auto; 0; @fallback Other(F64); }\n\
             use(t: Status, w: Width): Status;",
            &[
                "#[derive(Clone, Debug)]\npub enum Status {\n    _200 = 200,\n    _404 = 404,\n    F64(f64),\n}",
                "pub enum Width {\n    Auto = \"auto\",\n    _0 = 0,\n    F64(f64),\n}",
                "impl ::core::convert::From<f64> for Status {",
                "pub fn use_(t: &Status, w: &Width) -> Status;",
            ],
        );
    }

    /// An arm named by its number is a variant named for it: the number
    /// after `_`, its sign `Neg` and its point `_`.
    #[test]
    fn a_number_arm_is_a_variant_named_for_its_number() {
        check(
            "enum Digits { @js(\"auto\") Auto; 0; 1; -1; 0.5; }\n\
             enum Level { 0; 1; }\nenum Step { -1; 1; }\n\
             use(d: Digits, l: Level, s: Step);",
            &[
                "pub enum Digits {\n    Auto = \"auto\",\n    _0 = 0,\n    _1 = 1,\n    _Neg1 = -1,\n    _0_5 = 0.5,\n}",
                "#[repr(u32)]\npub enum Level {\n    _0 = 0u32,\n    _1 = 1u32,\n}",
                "#[repr(i32)]\npub enum Step {\n    _Neg1 = -1i32,\n    _1 = 1i32,\n}",
            ],
        );
    }

    /// Two arms spelt as one Rust name are numbered, and an alias names
    /// the variant of its arm.
    #[test]
    fn arms_spelt_alike_are_numbered() {
        check(
            "enum Mixed { @js(\"a\") _0; 0; }\n\
             enum Level { 1; @js(2) _1; Two = ._1; }\n\
             use(m: Mixed, l: Level);",
            &[
                "pub enum Mixed {\n    _0 = \"a\",\n    _02 = 0,\n}",
                "#[repr(u32)]\npub enum Level {\n    _1 = 1u32,\n    _12 = 2u32,\n}",
                "pub const Two: Level = Level::_12;",
            ],
        );
    }

    /// A numbered name is told apart as Rust reads it, and an alias is
    /// numbered after the variants, so it names none of them.
    #[test]
    fn a_numbered_name_is_no_other_variants_or_aliass() {
        check(
            "enum Kw { @js(\"a\") \"type\"; @js(\"b\") \"type!\"; @js(\"c\") type2; }\n\
             enum Level { 1; @js(2) _1; _12 = .1; }\n\
             use(k: Kw, l: Level);",
            &[
                "pub enum Kw {\n    Type = \"a\",\n    Type2 = \"b\",\n    Type22 = \"c\",\n}",
                "#[repr(u32)]\npub enum Level {\n    _1 = 1u32,\n    _12 = 2u32,\n}",
                "pub const _122: Level = Level::_1;",
            ],
        );
    }

    /// An arm is cased as a type is, a run of capitals one word, and two
    /// cased as one are numbered: the first declared keeps the name.
    #[test]
    fn an_arm_is_cased_as_a_type_is() {
        check(
            "enum VideoPixelFormat { @js(\"BGRA\") BGRA; @js(\"\") Empty; @js(\"no-referrer\") NoReferrer; \
             @js(\"1D\") N1D; @js(\"bgra\") Bgra; @js(\"I420\") I420; Usual = .BGRA; }\n\
             enum Level { 404; -1; @js(\"self\") Self; }\n\
             use(f: VideoPixelFormat, l: Level);",
            &[
                "pub enum VideoPixelFormat {\n    Bgra = \"BGRA\",\n    Empty = \"\",\n    NoReferrer = \"no-referrer\",\n    N1d = \"1D\",\n    Bgra2 = \"bgra\",\n    I420 = \"I420\",\n}",
                "pub const Usual: VideoPixelFormat = VideoPixelFormat::Bgra;",
            ],
        );
    }

    #[test]
    fn a_string_enum_states_no_doc_and_no_unit_fallback() {
        let out = check(
            "enum Kind { /// Text\n @js(\"text\") Text; /// Usual\n Usual = .Text; @fallback Unknown; }\nuse(k: Kind);",
            &["pub enum Kind {\n    Text = \"text\",\n}"],
        );
        assert!(!out.contains("doc") && !out.contains("Unknown"), "{out}");
    }

    /// wasm-bindgen has no enum of no variant, so an enum whose one arm
    /// is a unit `@fallback` is no string enum.
    #[test]
    fn a_unit_fallback_alone_is_no_string_enum() {
        let out = check("enum Only { @fallback Unknown; }\nuse(k: Only): Only;", &[]);
        assert!(!out.contains("enum Only"), "{out}");
    }

    #[test]
    fn statics_bind_where_the_enum_is_held_whole() {
        let statics = "enum Level: i32 { Low = 0; static parse(s: str): Level; }";
        check(
            statics,
            &["pub mod level {", "pub fn parse(s: &str) -> super::Level;"],
        );
        let ir = format!(
            "module \"m\" {{ {statics}\n class C {{ get level(): Level; }}\n export {{ C }}; }}"
        );
        let options =
            GenerateOptions::new().roots(vec![ts_gen_abi::surface::Root::Module("m".into())]);
        let out = rust(&format!("ir 1;\n{ir}"), &options);
        assert!(
            out.contains("pub enum Level") && !out.contains("parse"),
            "{out}"
        );
    }

    #[test]
    fn a_namespace_an_enum_merges_with_holds_its_statics() {
        check(
            "enum Level: i32 { Low = 0; static parse(s: str): Level; }\nnamespace Level { interface Options {} }",
            &["pub enum Level {\n    Low = 0u32,\n}\npub mod level {", "pub type Options;\n    }\n    #[wasm_bindgen]\n    extern \"C\" {\n        #[wasm_bindgen(js_namespace = \"Level\")]\n        pub fn parse(s: &str) -> super::Level;"],
        );
    }
}
