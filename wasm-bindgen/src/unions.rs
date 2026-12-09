//! Unions: the arms a `union` parameter expands in, the type a union is
//! read as, and the enums the output declares for the unions it reads.
//!
//! A read tells a union's arms apart at runtime, so the union is the
//! enum of the arms it can tell apart: literals as unit variants, any
//! other type as a tuple variant of its return lowering, shapes last.
//! Where the arms share a class, or come down to one type, the union
//! reads as that type, and where nothing tells them apart as `JsValue`.

use std::collections::{HashMap, HashSet};

use proc_macro2::{TokenStream, TokenTree};
use quote::quote;
use ts_gen_abi::ir::{ClassKind, Literal, Path, Scalar, Type, TypeRef};
use ts_gen_abi::naming as shared;
use ts_gen_abi::resolve::{Context, Location, Target, TypeDecl};
use ts_gen_abi::text::print_type;

use crate::aliases::Kind;
use crate::errors::Kin;
use crate::names::{ident, js_namespace_attr, At};
use crate::naming::{number_literal_pascal, to_enum_variant, to_pascal_case};
use crate::overloads::{Arm, Given};
use crate::types::{handle, Pos, Unbound};
use crate::Gen;

/// The longest name a union's arms spell in full, and the length its
/// leading arms keep in a longer one.
const NAME_LIMIT: usize = 64;
const NAME_KEPT: usize = 48;

/// The enums the output's unions read as, in the order each is first
/// named.
#[derive(Clone, Default)]
pub(crate) struct Table {
    enums: Vec<Entry>,
    /// The type names taken at the top level.
    taken: HashSet<String>,
    /// The alias that names each union of two arms or more, by the arms.
    pub(crate) named_arms: HashMap<String, Type>,
    /// The top-level alias that names an enum for each union, and the
    /// arms it writes, by the union's arms with an enum among them as its
    /// literals.
    pub(crate) declared: HashMap<String, (Type, String)>,
    /// The enum a variable of each union is, by the union's arms: the
    /// key of the one an alias of literals declares, or a top-level alias
    /// that admits no empty names.
    pub(crate) variables: HashMap<String, String>,
    /// What each alias the output declares is, once asked.
    pub(crate) aliases: HashMap<Location, crate::aliases::Kind>,
    /// The enum of each instance of a generic alias an argument takes
    /// whole, by the instance's name.
    pub(crate) instances: HashMap<String, std::rc::Rc<crate::aliases::Whole>>,
}

#[derive(Clone)]
struct Entry {
    /// The arms the enum tells apart, spelled.
    key: String,
    name: String,
    /// The Rust module that declares it: an alias's, where the alias
    /// declares it, else the top level.
    module: Vec<String>,
    /// Its item at the end of the output; none for one an alias declares
    /// where it stands.
    item: Option<TokenStream>,
    /// The shapes its `Object` arm stands for, over every union read as
    /// it: none for an enum an alias declares where it stands, which
    /// says what it holds.
    merged: Option<Vec<String>>,
}

/// What a union reads as.
pub(crate) enum Reading {
    /// An enum of the table, by its place.
    Enum(usize),
    /// One type every arm is.
    One(Type),
    /// The object every arm, each a shape, is.
    Object,
    /// Any value: nothing tells the arms apart.
    Erased,
}

/// One variant of a union's enum.
pub(crate) struct Variant {
    pub name: String,
    /// The arm: a literal, or the type its payload holds.
    pub ty: Type,
    pub payload: Option<TokenStream>,
    /// Whether its `Object` stands for a view of a buffer, which an
    /// argument takes as any object.
    pub view: bool,
}

/// The enum a union's arms make, before it is named.
pub(crate) struct Arms {
    pub key: String,
    /// The name its arms spell.
    spelled: String,
    pub variants: Vec<Variant>,
    pub fallback: bool,
    /// Whether a read gives each arm written as itself: no shapes share
    /// an arm, none takes any value, and none is a view.
    pub exact: bool,
    /// The shapes that share its `Object` arm, as the IR spells each.
    merged: Vec<String>,
}

impl Table {
    /// Takes `name` at the top level, so no enum is named it.
    pub(crate) fn reserve(&mut self, name: String) {
        self.taken.insert(name);
    }

    /// `name`, numbered where it is taken.
    pub(crate) fn declare(&mut self, name: &str) -> String {
        let mut out = name.to_string();
        let mut n = 2;
        while !self.taken.insert(out.clone()) {
            out = format!("{name}{n}");
            n += 1;
        }
        out
    }

    /// How many enums are named.
    pub(crate) fn len(&self) -> usize {
        self.enums.len()
    }

    /// Forgets the enum of the arms `key`, where it was named after the
    /// first `from` and isn't `keep`: nothing names it yet.
    pub(crate) fn forget(&mut self, from: usize, key: &str, keep: &str) {
        let found = self.enums.iter().position(|e| e.key == key);
        if let Some(i) = found.filter(|i| *i >= from && self.enums[*i].name != keep) {
            self.taken.remove(&self.enums.remove(i).name);
        }
    }

    /// The name and module of the enum of the arms `key`.
    pub(crate) fn named(&self, key: &str) -> Option<(&str, &[String])> {
        let found = self.enums.iter().find(|e| e.key == key)?;
        Some((&found.name, &found.module))
    }

    /// The enum a variable of the union of `arms` is.
    fn of_variable(&self, arms: &str) -> Option<usize> {
        let key = self.variables.get(arms)?;
        self.enums.iter().position(|e| &e.key == key)
    }

    /// Names the enum of the arms `key`, where none is: `name`, declared
    /// in `module` by an alias, or with `item` at the end of the output.
    pub(crate) fn name(
        &mut self,
        key: &str,
        name: String,
        module: Vec<String>,
        item: Option<TokenStream>,
    ) -> usize {
        let found = self.enums.iter().position(|e| e.key == key);
        found.unwrap_or_else(|| {
            self.enums.push(Entry {
                key: key.to_string(),
                name,
                module,
                item,
                merged: None,
            });
            self.enums.len() - 1
        })
    }

    /// Has the enum at `i` tell of the shapes its `Object` arm stands
    /// for, those of `arms` among them.
    pub(crate) fn tells_shapes(&mut self, i: usize, arms: &Arms) {
        let merged = self.enums[i].merged.get_or_insert_with(Vec::new);
        for shape in &arms.merged {
            if !merged.contains(shape) {
                merged.push(shape.clone());
            }
        }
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
fn under_empties(mut t: Type, undefined: bool, null: bool) -> Type {
    for (admits, null) in [(undefined, false), (null, true)] {
        if admits {
            t = Type::Nullable(Box::new(t), null);
        }
    }
    t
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

/// Whether `t` is a view of a buffer: any typed array or `DataView`.
fn is_view(t: &Type) -> bool {
    *t == global("ArrayBufferView")
}

impl<'a> Gen<'a> {
    /// The arms of a `union` parameter of type `t`: one per arm of its
    /// union, a union that is an arm as its own arms, each type once. An
    /// alias of string literals that is an arm is its literals, as the
    /// IR lists them (IR.md §8), but for a `field`, whose read keeps it.
    pub(crate) fn union_arms(
        &self,
        t: &Type,
        field: bool,
        cx: &Context<'_>,
        at: &At<'_>,
    ) -> Result<Vec<Arm>, Unbound> {
        let mut arms: Vec<Arm> = Vec::new();
        let mut given = Vec::new();
        self.flatten(t, cx, &mut given, (0, false, Some((at, field))));
        for ty in normal(given) {
            // An alias that is an arm is taken as it is alone.
            if let Some(whole) = self.whole_arm(&ty, cx, at) {
                arms.push(whole);
                continue;
            }
            if let Some(buffer) = self.buffer_arms(&ty, cx, at) {
                arms.extend(buffer?);
                continue;
            }
            let arm = match &ty {
                Type::Lit(l @ Literal::Str(_)) => Arm {
                    ty: ty.clone(),
                    word: String::new(),
                    given: Given::Const(l.clone()),
                },
                _ => self.arm(&ty, self.ty(&ty, cx, at, Pos::Arg)?, cx),
            };
            arms.push(arm);
        }
        Ok(arms)
    }

    /// The arms of the union `t`, written in `cx`, as a read tells them:
    /// [`Gen::given_arms`], but where every arm is a string literal, or
    /// an integer literal, an enum among them is its literals.
    pub(crate) fn flat(&self, t: &Type, cx: &Context<'_>) -> Vec<Type> {
        let deep = self.written(t, cx);
        let string = |a: &Type| matches!(a, Type::Lit(Literal::Str(_)));
        match deep.iter().all(string) || integers(&deep) {
            true => normal(deep),
            false => self.given_arms(t, cx),
        }
    }

    /// The arms of the union `t`, written in `cx`, as an argument gives
    /// them: each type once, an enum that is an arm as that enum, a
    /// number literal beside another kind of arm a number, and a boolean
    /// literal a boolean.
    pub(crate) fn given_arms(&self, t: &Type, cx: &Context<'_>) -> Vec<Type> {
        normal(self.named_arms(t, cx))
    }

    /// The arms of the union `t`, written in `cx`, less its empties: a
    /// union that is an arm as its own arms, each readable from any
    /// context.
    pub(crate) fn written(&self, t: &Type, cx: &Context<'_>) -> Vec<Type> {
        let mut out = Vec::new();
        self.flatten(t, cx, &mut out, (0, true, None));
        out
    }

    /// [`Gen::written`], an enum that is an arm kept as the arm: what
    /// names the union.
    pub(crate) fn named_arms(&self, t: &Type, cx: &Context<'_>) -> Vec<Type> {
        let mut out = Vec::new();
        self.flatten(t, cx, &mut out, (0, false, None));
        out
    }

    /// The arms of `t`: an enum that is an arm as its literals where
    /// `deep`, and an alias that is one as itself where `whole` is where
    /// a parameter takes it as its argument enum, and whether it writes
    /// a field. A parameter of no field has an alias of string literals
    /// as those literals.
    fn flatten(
        &self,
        t: &Type,
        cx: &Context<'_>,
        out: &mut Vec<Type>,
        (depth, deep, whole): (usize, bool, Option<(&At<'_>, bool)>),
    ) {
        let (bare, ..) = self.symbols.empties(t, cx);
        let Type::Union(written) = self.head(t, cx) else {
            out.push(self.symbols.absolute(&bare, cx, &HashMap::new()));
            return;
        };
        // The IR reads an enum that is an arm as its literals, and the
        // union without its empties is those arms.
        let arms = match deep {
            true => self.symbols.union(&written, cx).0,
            false => self.as_written(t, cx).unwrap_or(written),
        };
        for mut a in arms {
            while let Type::Nullable(inner, _) = a {
                a = *inner;
            }
            let taken = whole.is_some_and(|(at, _)| self.whole_arm(&a, cx, at).is_some());
            let string = |a: &Type| matches!(a, Type::Lit(Literal::Str(_)));
            let listed = whole.is_some_and(|(_, field)| !field)
                && self.is_union(&a, cx)
                && self.written(&a, cx).iter().all(string);
            let kept = !deep && !listed && self.is_enum(&a, cx) || taken;
            // A recursive alias stops where it comes back to itself.
            if depth < 8 && !kept && self.is_union(&a, cx) {
                self.flatten(&a, cx, out, (depth + 1, deep, whole));
                continue;
            }
            let a = match kept {
                true => a,
                false => self.symbols.empties(&a, cx).0,
            };
            let a = self.symbols.absolute(&a, cx, &HashMap::new());
            if !(matches!(a, Type::Lit(_)) && out.contains(&a)) {
                out.push(a);
            }
        }
    }

    /// The arms of the union `t` as they are written, through its
    /// aliases and its empties.
    fn as_written(&self, t: &Type, cx: &Context<'_>) -> Option<Vec<Type>> {
        let mut t = t.clone();
        for _ in 0..64 {
            t = match t {
                Type::Nullable(inner, _) => *inner,
                Type::Named(_) => match self.head(&t, cx) {
                    Type::Named(_) => break,
                    head => head,
                },
                _ => break,
            };
        }
        match t {
            Type::Union(arms) => Some(arms),
            _ => None,
        }
    }

    /// The arms of the union `t` as it writes them, an alias among them
    /// under its own name: what names the union.
    fn spelled_arms(&self, t: &Type, cx: &Context<'_>) -> Vec<Type> {
        fn each(arms: Vec<Type>, out: &mut Vec<Type>) {
            for mut a in arms {
                while let Type::Nullable(inner, _) = a {
                    a = *inner;
                }
                match a {
                    Type::Union(inner) => each(inner, out),
                    a if out.contains(&a) => {}
                    a => out.push(a),
                }
            }
        }
        let mut out = Vec::new();
        each(self.as_written(t, cx).unwrap_or_default(), &mut out);
        let absolute = |a: &Type| self.symbols.absolute(a, cx, &HashMap::new());
        out.iter().map(absolute).collect()
    }

    /// The union written under the empties of `t`, where its arms have
    /// none of their own: [`Symbols::empties`] reads an enum that is an
    /// arm as its literals, and Rust keeps it an arm.
    pub(crate) fn union_under(&self, t: &Type, cx: &Context<'_>) -> Option<Type> {
        let mut t = t;
        while let Type::Nullable(inner, _) = t {
            t = inner;
        }
        let plain = matches!(self.symbols.empties(t, cx), (_, false, false));
        (matches!(t, Type::Union(_)) && plain).then(|| t.clone())
    }

    /// Whether `t` is a union, written in place or through its aliases.
    pub(crate) fn is_union(&self, t: &Type, cx: &Context<'_>) -> bool {
        matches!(self.head(t, cx), Type::Union(_))
    }

    /// What `t` is under its empties and through its aliases, but for a
    /// lib's alias that is [one type](Gen::lib_whole) of `js_sys`.
    fn head(&self, t: &Type, cx: &Context<'_>) -> Type {
        let (mut t, ..) = self.symbols.empties(t, cx);
        for _ in 0..64 {
            let Type::Named(r) = &t else { break };
            let lib = self.symbols.lib_of(&r.path, cx).is_some();
            let whole = |(loc, _): (Location, _)| self.lib_whole(&loc, lib);
            if self.symbols.resolve_decl(&r.path, cx).is_some_and(whole) {
                break;
            }
            match self.symbols.unfold(r, cx) {
                Some((_, unfolded)) => t = unfolded,
                None => break,
            }
        }
        t
    }

    /// The type every one of `arms` is, where they share one narrower
    /// than `Object`: strings and string literals a string, integers a
    /// number, classes their nearest common ancestor.
    pub(crate) fn lub(&self, arms: &[Type], cx: &Context<'_>) -> Option<Type> {
        // An enum that is an arm is the primitive its literals are.
        let arms: Vec<Type> = arms.iter().flat_map(|a| self.written(a, cx)).collect();
        let arms = &arms[..];
        let all = |f: &dyn Fn(&Type) -> bool| arms.iter().all(f);
        if all(&|a| matches!(a, Type::Str | Type::StrBox | Type::Lit(Literal::Str(_)))) {
            return Some(Type::Str);
        }
        if all(&|a| matches!(a, Type::Lit(Literal::Int(_)) | Type::Scalar(Scalar::F64))) {
            return Some(Type::Scalar(Scalar::F64));
        }
        let mut chains = Vec::new();
        for a in arms {
            let Type::Named(r) = a else { return None };
            let class = matches!(
                self.symbols.resolve_decl(&r.path, cx),
                Some((_, TypeDecl::Class(_)))
            );
            if !r.args.is_empty() || !class {
                return None;
            }
            chains.push(self.lineage(&r.path, cx, 0));
        }
        let shared = |k: &&Kin<'_>| chains[1..].iter().all(|c| c.contains(k));
        match chains.first()?.iter().find(shared)? {
            Kin::Declared(loc, _) => Some(Type::Named(TypeRef {
                path: loc.absolute(),
                args: Vec::new(),
            })),
            Kin::Named(name) => (name != "Object").then(|| global(name)),
        }
    }

    /// Whether `t` is a shape: an interface the output declares, which
    /// has no runtime class.
    pub(crate) fn is_shape(&self, t: &Type, cx: &Context<'_>) -> bool {
        let Type::Named(r) = t else { return false };
        let lib = self.symbols.lib_of(&r.path, cx).is_some();
        match self.symbols.resolve_decl(&r.path, cx) {
            Some((loc, TypeDecl::Class(c))) => {
                c.kind == ClassKind::Interface && !lib && !self.stands_for_external(c, &loc)
            }
            _ => false,
        }
    }

    pub(crate) fn names_type_param(&self, t: &Type, cx: &Context<'_>) -> bool {
        let mut found = false;
        t.walk(&mut |t| found |= self.is_type_param(t, cx));
        found
    }

    /// The enum the arms `flat` make, where a read can tell two or more
    /// of them apart, and `Ok(None)` where it can't. `written` are the
    /// arms as the union lists them, which name it.
    pub(crate) fn enum_arms(
        &self,
        written: &[Type],
        flat: &[Type],
        at: &At<'_>,
    ) -> Result<Option<Arms>, Unbound> {
        let cx = Context::default();
        let aliased =
            |arms: &[Type]| -> Vec<Type> { arms.iter().map(|a| self.aliased(a)).collect() };
        let (written, flat) = (aliased(written), aliased(flat));
        let mut kept: Vec<(Type, Option<TokenStream>)> = Vec::new();
        let mut shapes: Vec<(Type, Option<TokenStream>)> = Vec::new();
        let mut payloads: Vec<String> = Vec::new();
        let (mut catch_all, mut exact) = (false, true);
        // A `buffer` is one of two classes.
        let classes = |a: &Type| match a {
            Type::Buffer => vec![global("ArrayBuffer"), global("ArrayBufferView")],
            a => vec![a.clone()],
        };
        for a in flat.iter().flat_map(classes) {
            if matches!(a, Type::Lit(_)) {
                kept.push((a, None));
                continue;
            }
            exact &= !is_view(&a);
            let payload = self.ty(&a, &cx, at, Pos::Ret)?;
            let text = payload.to_string();
            if text == "JsValue" {
                catch_all = true;
            } else if payloads.contains(&text) {
                continue;
            } else if text == "Object" || text.starts_with("Object <") || self.is_shape(&a, &cx) {
                payloads.push(text);
                shapes.push((a, Some(payload)));
            } else {
                payloads.push(text);
                kept.push((a, Some(payload)));
            }
        }
        // Shapes can't be told apart, so several are the one `Object`.
        let merged = shapes.len() > 1;
        let spelled_shape = |(a, _): &(Type, Option<TokenStream>)| print_type(&by_name(a));
        let sharing: Vec<String> = match merged {
            true => shapes.iter().map(spelled_shape).collect(),
            false => Vec::new(),
        };
        exact &= !merged && !catch_all;
        let shape = match merged {
            true => Some((global("Object"), Some(quote! { Object }))),
            false => shapes.pop(),
        };
        let fallback = shape.is_some() && !catch_all;
        kept.extend(shape);
        if catch_all {
            kept.push((Type::Any, Some(quote! { JsValue })));
        }
        if kept.len() < 2 {
            return Ok(None);
        }
        let mut key: Vec<String> = kept.iter().map(|(a, _)| print_type(a)).collect();
        key.extend(fallback.then(|| "fallback".to_string()));
        let named: Vec<&Type> = match merged {
            true => kept.iter().map(|(a, _)| a).collect(),
            false => written.iter().collect(),
        };
        Ok(Some(Arms {
            key: key.join(" | "),
            spelled: spelled(&named),
            variants: variants(kept, &|e| self.ty(e, &cx, at, Pos::Elem).ok()),
            fallback,
            exact,
            merged: sharing,
        }))
    }

    /// The list `a` of a union an alias names as a list of that alias,
    /// which names it.
    fn aliased(&self, a: &Type) -> Type {
        let (Type::Array(e) | Type::ArrBox(e)) = a else {
            return a.clone();
        };
        let key = self.arms_key(e, &Context::default());
        match (&**e, self.unions.borrow().named_arms.get(&key)) {
            (Type::Union(_), Some(alias)) => Type::Array(Box::new(alias.clone())),
            _ => a.clone(),
        }
    }

    /// The arms of `t`, an enum among them as its literals: what a union
    /// and the same union of an alias's literals written out share.
    pub(crate) fn literal_key(&self, t: &Type, cx: &Context<'_>) -> String {
        let arms: Vec<String> = normal(self.written(t, cx)).iter().map(print_type).collect();
        arms.join(" | ")
    }

    /// The union `t` writes in place as the top-level alias that names an
    /// enum for it, where the alias writes other arms: an alias of
    /// literals among them, which `t` lists (IR.md §8).
    pub(crate) fn declared(&self, t: &Type, cx: &Context<'_>) -> Option<Type> {
        match t {
            Type::Nullable(inner, null) => {
                Some(Type::Nullable(Box::new(self.declared(inner, cx)?), *null))
            }
            Type::Union(_) => {
                let table = self.unions.borrow();
                let (alias, arms) = table.declared.get(&self.literal_key(t, cx))?;
                (*arms != self.arms_key(t, cx)).then(|| alias.clone())
            }
            _ => None,
        }
    }

    /// The arms of `t`, spelled: what an alias of a union and that union
    /// written out share.
    pub(crate) fn arms_key(&self, t: &Type, cx: &Context<'_>) -> String {
        let arms: Vec<String> = self.flat(t, cx).iter().map(print_type).collect();
        arms.join(" | ")
    }

    /// The enum an argument takes for the arms `flat`, each a variant in
    /// the order written: a view as the `Object` an argument takes it as,
    /// and two arms of one payload one variant.
    pub(crate) fn argument_arms(&self, flat: &[Type], at: &At<'_>) -> Result<Arms, Unbound> {
        let cx = Context::default();
        let mut kept: Vec<(Type, Option<TokenStream>)> = Vec::new();
        let mut payloads: Vec<String> = Vec::new();
        let classes = |a: &Type| match a {
            Type::Buffer => vec![global("ArrayBuffer"), global("ArrayBufferView")],
            a => vec![a.clone()],
        };
        for a in flat.iter().flat_map(classes) {
            let payload = match is_view(&a) {
                true => quote! { Object },
                false => self.ty(&a, &cx, at, Pos::Ret)?,
            };
            let text = payload.to_string();
            if !payloads.contains(&text) {
                payloads.push(text);
                kept.push((a, Some(payload)));
            }
        }
        let key: Vec<String> = kept.iter().map(|(a, _)| print_type(a)).collect();
        Ok(Arms {
            key: format!("argument {}", key.join(" | ")),
            spelled: spelled(&flat.iter().collect::<Vec<_>>()),
            variants: variants(kept, &|e| self.ty(e, &cx, at, Pos::Elem).ok()),
            fallback: false,
            exact: false,
            merged: Vec::new(),
        })
    }

    /// The item of the enum `arms` under the name `id`. An alias declared
    /// at `declared` states the integers an enum of integer literals
    /// holds and the namespace JS has it in, as a declared enum does.
    pub(crate) fn enum_item(
        &self,
        id: &syn::Ident,
        arms: &Arms,
        declared: Option<&At<'_>>,
    ) -> TokenStream {
        let int = |v: &Variant| match v.ty {
            Type::Lit(Literal::Int(n)) => Some(n),
            _ => None,
        };
        let negative = arms.variants.iter().filter_map(int).any(|n| n < 0);
        let repr = declared.filter(|_| arms.variants.iter().all(|v| int(v).is_some()));
        let variants = arms.variants.iter().map(|v| {
            let name = ident(&v.name);
            match (&v.ty, &v.payload) {
                (_, Some(payload)) => quote! { #name(#payload) },
                (Type::Lit(Literal::Int(n)), _) => {
                    let lit = match (repr.is_some(), negative) {
                        (false, _) => proc_macro2::Literal::u64_unsuffixed(n.unsigned_abs()),
                        (true, false) => proc_macro2::Literal::u32_suffixed(*n as u32),
                        (true, true) => proc_macro2::Literal::i32_suffixed(n.abs() as i32),
                    };
                    let sign = (*n < 0).then(|| quote! { - });
                    quote! { #name = #sign #lit }
                }
                (Type::Lit(Literal::Str(s)), _) => quote! { #name = #s },
                _ => quote! { #name },
            }
        });
        let mut attrs = vec![quote! { private }];
        attrs.extend(arms.fallback.then(|| quote! { fallback }));
        attrs.extend(repr.and_then(|at| js_namespace_attr(&self.js_namespace(at))));
        let repr = repr.map(|_| match negative {
            true => quote! { #[repr(i32)] },
            false => quote! { #[repr(u32)] },
        });
        let derives = match arms.variants.iter().any(|v| v.payload.is_some()) {
            true => quote! { #[derive(Clone, Debug)] },
            false => quote! { #[derive(Debug, Clone, Copy, PartialEq, Eq)] },
        };
        quote! {
            #[wasm_bindgen(#(#attrs),*)]
            #derives
            #repr
            pub enum #id {
                #(#variants),*
            }
        }
    }

    /// The table's enum of `arms`: the one already named for them, else a
    /// new one, named by its arms and declared at the end of the output.
    pub(crate) fn declare_enum(&self, arms: Arms) -> usize {
        let mut table = self.unions.borrow_mut();
        let found = table.enums.iter().position(|e| e.key == arms.key);
        let i = found.unwrap_or_else(|| {
            let name = table.declare(&arms.spelled);
            let item = self.enum_item(&ident(&name), &arms, None);
            let i = table.name(&arms.key, name, Vec::new(), Some(item));
            table.enums[i].merged = Some(Vec::new());
            i
        });
        if table.enums[i].merged.is_some() {
            table.tells_shapes(i, &arms);
        }
        i
    }

    /// The path from `at` of `name`, declared in the Rust module `module`.
    pub(crate) fn path_to(&self, module: &[String], name: &str, at: &At<'_>) -> TokenStream {
        let from = self.rust_mod_at(at);
        let id = ident(name);
        let common = module.iter().zip(&from).take_while(|(a, b)| a == b).count();
        let ups = (common..from.len()).map(|_| quote! { super:: });
        let downs = module[common..].iter().map(|s| ident(s));
        quote! { #(#ups)* #(#downs ::)* #id }
    }

    /// The path of the table's enum at `i` from `at`. One at the end of
    /// the output is named bare, which every module's glob import of its
    /// parent brings in.
    pub(crate) fn enum_path(&self, i: usize, at: &At<'_>) -> TokenStream {
        let table = self.unions.borrow();
        let found = &table.enums[i];
        match found.item {
            Some(_) => self.path_to(&self.rust_mod_at(at), &found.name, at),
            None => self.path_to(&found.module, &found.name, at),
        }
    }

    /// The enum a read of the union `t`, written in `cx`, takes, where it
    /// takes one: integer literals alone, a string literal among its
    /// arms, or arms with no type in common.
    pub(crate) fn read_arms(&self, t: &Type, cx: &Context<'_>) -> Result<Option<Arms>, Unbound> {
        self.read_arms_at(t, cx, &At::default())
    }

    /// [`Gen::read_arms`], each payload as `at` names it: where an alias
    /// declares the enum.
    pub(crate) fn read_arms_at(
        &self,
        t: &Type,
        cx: &Context<'_>,
        at: &At<'_>,
    ) -> Result<Option<Arms>, Unbound> {
        let flat = self.flat(t, cx);
        if flat.len() < 2 {
            return Ok(None);
        }
        if !integers(&flat) {
            let string = |a: &Type| matches!(a, Type::Lit(Literal::Str(_)));
            let literal = self.written(t, cx).iter().any(string);
            // An enum declares no type parameter to hold an arm over one.
            let generic = flat.iter().any(|a| self.names_type_param(a, cx));
            if generic || !literal && self.lub(&flat, cx).is_some() {
                return Ok(None);
            }
        }
        // A number literal beside another kind of arm names a number.
        self.enum_arms(&normal(self.spelled_arms(t, cx)), &flat, at)
    }

    /// What the union `t`, written in `cx`, reads as.
    pub(crate) fn reading(&self, t: &Type, cx: &Context<'_>) -> Result<Reading, Unbound> {
        let flat = self.flat(t, cx);
        if let [one] = &flat[..] {
            return Ok(Reading::One(one.clone()));
        }
        Ok(match self.read_arms(t, cx)? {
            Some(arms) => Reading::Enum(self.declare_enum(arms)),
            None => self.shared(&flat, cx),
        })
    }

    /// The enum the union `t` reads as, where it reads as one: its name
    /// and its path from `at`.
    pub(crate) fn read_enum(
        &self,
        t: &Type,
        cx: &Context<'_>,
        at: &At<'_>,
    ) -> Result<Option<(String, TokenStream)>, Unbound> {
        let Reading::Enum(i) = self.reading(t, cx)? else {
            return Ok(None);
        };
        let name = self.unions.borrow().enums[i].name.clone();
        Ok(Some((name, self.enum_path(i, at))))
    }

    /// [`Gen::read_enum`] of a field whose setters state the arms `t`:
    /// the enum already read of those arms in another order, which is
    /// its getter's.
    pub(crate) fn field_enum(
        &self,
        t: &Type,
        cx: &Context<'_>,
        at: &At<'_>,
    ) -> Result<Option<(String, TokenStream)>, Unbound> {
        let Some(arms) = self.read_arms(t, cx)? else {
            return Ok(None);
        };
        let sorted = |key: &str| {
            let mut arms: Vec<&str> = key.split(" | ").collect();
            arms.sort_unstable();
            arms.join(" | ")
        };
        let key = sorted(&arms.key);
        let read = |e: &Entry| e.key != arms.key && sorted(&e.key) == key;
        let found = self.unions.borrow().enums.iter().position(read);
        let i = found.unwrap_or_else(|| self.declare_enum(arms));
        let name = self.unions.borrow().enums[i].name.clone();
        Ok(Some((name, self.enum_path(i, at))))
    }

    /// What the arms `flat` have in common.
    pub(crate) fn shared(&self, flat: &[Type], cx: &Context<'_>) -> Reading {
        match self.lub(flat, cx) {
            Some(lub) => Reading::One(lub),
            None if flat.iter().all(|a| self.is_shape(a, cx)) => Reading::Object,
            None => Reading::Erased,
        }
    }

    /// Whether `t`, under its empties, is a union of shapes that share no
    /// class: what a read keeps as the object each is.
    pub(crate) fn is_shapes(&self, t: &Type, cx: &Context<'_>) -> bool {
        self.is_union(t, cx) && matches!(self.shared(&self.flat(t, cx), cx), Reading::Object)
    }

    /// `t`, an argument or a default of a declared generic, with each
    /// union of shapes in it as any value, which any instantiation
    /// passes (CONVENTIONS.md, "Subtyping LUB across unions").
    pub(crate) fn passed(&self, t: &Type, cx: &Context<'_>) -> Type {
        t.map(&|t| {
            if self.is_shapes(t, cx) {
                self.warn_erased(&Type::Union(self.written(t, cx)), cx);
                return Some(Type::Any);
            }
            // A declared generic inside it passes its own.
            let Type::Named(r) = t else { return None };
            let declared = !r.args.is_empty()
                && self.symbols.lib_of(&r.path, cx).is_none()
                && matches!(
                    self.symbols.resolve_decl(&r.path, cx),
                    Some((_, TypeDecl::Class(_)))
                );
            declared.then(|| t.clone())
        })
    }

    /// Whether an alias names the enum of `d`, a union of string literals
    /// written in place as a type parameter's default: one no alias
    /// names declares no enum, and is the string each is. `None` where
    /// `d` is no such union.
    pub(crate) fn default_named(&self, d: &Type, cx: &Context<'_>) -> Option<bool> {
        let string = |a: &Type| matches!(a, Type::Lit(Literal::Str(_)));
        let literals = matches!(d, Type::Union(_)) && self.written(d, cx).iter().all(string);
        let named = || self.unions.borrow().of_variable(&self.arms_key(d, cx));
        literals.then(|| named().is_some())
    }

    /// `t`, a union of shapes, as the object each is, under its empties.
    pub(crate) fn objects(&self, t: &Type, cx: &Context<'_>) -> Type {
        self.warn_shapes(&Type::Union(self.written(t, cx)), cx);
        let (_, undefined, null) = self.symbols.empties(t, cx);
        under_empties(global("Object"), undefined, null)
    }

    /// The Rust type of the union `t` at `pos`.
    pub(crate) fn union(
        &self,
        t: &Type,
        cx: &Context<'_>,
        at: &At<'_>,
        pos: Pos,
    ) -> Result<TokenStream, Unbound> {
        // An arm's empties are the union's.
        let (bare, undefined, null) = self.symbols.empties(t, cx);
        if undefined || null {
            return self.nullable(&under_empties(bare, undefined, null), cx, at, pos);
        }
        let flat = self.flat(t, cx);
        let string = |a: &Type| matches!(a, Type::Lit(Literal::Str(_)));
        let literals = integers(&flat) || flat.iter().all(string);
        // A type argument is named by the literals it holds, whatever
        // aliases name them.
        let deep = Type::Union(self.written(t, cx));
        let read = match pos {
            Pos::Param | Pos::ParamJs => &deep,
            _ => t,
        };
        let reading = match self.holds_enum(pos, literals) {
            true => self.reading(read, cx)?,
            false => self.shared(&flat, cx),
        };
        match reading {
            Reading::Enum(i) => Ok(self.enum_path(i, at)),
            Reading::One(one) => self.ty(&one, cx, at, pos),
            // A declared generic's argument and a default keep `JsValue`,
            // which any instantiation passes.
            Reading::Object if !matches!(pos, Pos::Param | Pos::ParamJs) => {
                self.warn_shapes(t, cx);
                Ok(handle(quote! { Object }, pos))
            }
            Reading::Object | Reading::Erased => {
                self.warn_erased(t, cx);
                Ok(handle(quote! { JsValue }, pos))
            }
        }
    }

    /// The union `t`, written in `cx`, as a warning spells it: each path
    /// from the top level, so it is one spelling wherever it is reached.
    fn spelling(&self, t: &Type, cx: &Context<'_>) -> String {
        print_type(&by_name(&self.symbols.absolute(t, cx, &Default::default())))
    }

    /// Says that the union `t` is read as any value.
    fn warn_erased(&self, t: &Type, cx: &Context<'_>) {
        let union = self.spelling(t, cx);
        self.warn(format!(
            "union `{union}` has no common supertype, erased to JsValue"
        ));
    }

    /// Says that the union `t` is read as the object each arm is.
    fn warn_shapes(&self, t: &Type, cx: &Context<'_>) {
        let union = self.spelling(t, cx);
        self.warn(format!(
            "union `{union}` of shapes can't be told apart, read as Object"
        ));
    }

    /// The Rust type of a variable of type `t`. A union, written as its
    /// type or named by an alias, is the enum an alias names for every
    /// read of its arms, else the type they share: a variable names no
    /// enum of its own.
    pub(crate) fn variable(
        &self,
        t: &Type,
        cx: &Context<'_>,
        at: &At<'_>,
    ) -> Result<TokenStream, Unbound> {
        let (bare, undefined, null) = self.symbols.empties(t, cx);
        let flat = self.flat(&bare, cx);
        let shared = match self.variable_union(t, cx).filter(|_| flat.len() > 1) {
            Some(written) => {
                // An alias that admits an empty is no enum of its arms alone.
                let mut under = t;
                while let Type::Nullable(inner, _) = under {
                    under = inner;
                }
                let whole = matches!(under, Type::Union(_))
                    || matches!(self.symbols.empties(under, cx), (_, false, false));
                let named = match whole {
                    true => self.unions.borrow().of_variable(&self.arms_key(&bare, cx)),
                    false => None,
                };
                match (named, self.shared(&flat, cx)) {
                    (Some(i), _) => self.enum_path(i, at),
                    (_, Reading::One(one)) => self.ty(&one, cx, at, Pos::Ret)?,
                    (_, Reading::Object) => {
                        self.warn_shapes(&written, cx);
                        quote! { Object }
                    }
                    (_, Reading::Enum(_) | Reading::Erased) => {
                        self.warn_erased(&written, cx);
                        quote! { JsValue }
                    }
                }
            }
            // A `buffer` is two classes, with no type in common.
            None if self.symbols.head(&bare, cx) == Type::Buffer => self.buffer(at, Pos::Inner)?,
            None => return self.ty(t, cx, at, Pos::Ret),
        };
        Ok(match (undefined, null) {
            (false, false) => shared,
            (true, true) if self.options.experimental_generic_mono => {
                quote! { Nullable<Option<#shared>> }
            }
            (true, true) => quote! { Option<Nullable<#shared>> },
            _ => quote! { Option<#shared> },
        })
    }

    /// The union a variable of type `t` reads the arms of, as it is
    /// written: `t` under its empties, or what an alias it names declares.
    /// An alias of literals is its own enum, and no union to read.
    fn variable_union(&self, t: &Type, cx: &Context<'_>) -> Option<Type> {
        let mut t = t.clone();
        // A valid IR's aliases reach a type constructor.
        for _ in 0..64 {
            t = match t {
                Type::Nullable(inner, _) => *inner,
                Type::Union(_) => return Some(t),
                Type::Named(r) => {
                    let Some(Target::Decl(loc, TypeDecl::Alias(a))) =
                        self.symbols.resolve(&r.path, cx)
                    else {
                        return None;
                    };
                    let through = matches!(self.alias_kind(loc, a), Kind::Whole(_) | Kind::Plain);
                    let lib = self.symbols.lib_of(&r.path, cx).is_some();
                    match through && !lib {
                        true => self.symbols.unfold(&r, cx)?.1,
                        false => return None,
                    }
                }
                _ => return None,
            };
        }
        None
    }

    /// Whether an enum crosses as itself at `pos`: a read, an argument of
    /// `literals` alone, and under mono a list's element and a type
    /// argument of literals.
    pub(crate) fn holds_enum(&self, pos: Pos, literals: bool) -> bool {
        let mono = self.options.experimental_generic_mono;
        match pos {
            Pos::Ret | Pos::RetJs => true,
            Pos::Arg | Pos::Opt => literals,
            Pos::Elem | Pos::ElemArg => mono,
            Pos::Param | Pos::ParamJs => mono && literals,
            Pos::Inner | Pos::InnerArg => false,
        }
    }

    /// The enums declared at the end of the output.
    pub(crate) fn union_enums(&self) -> TokenStream {
        let table = self.unions.borrow();
        for e in &table.enums {
            if let Some(merged) = e.merged.as_ref().filter(|m| !m.is_empty()) {
                self.warn(format!(
                    "`{}` in one union can't be told apart at runtime; they share one `Object` arm of `{}`",
                    merged.join("`, `"),
                    e.name
                ));
            }
        }
        let items = table.enums.iter().filter_map(|e| e.item.as_ref());
        quote! { #(#items)* }
    }
}

/// The variants of the arms `kept`, each named for its literal or its
/// payload, a name used twice numbered. `held` is the type of a list's
/// element.
fn variants(
    kept: Vec<(Type, Option<TokenStream>)>,
    held: &dyn Fn(&Type) -> Option<TokenStream>,
) -> Vec<Variant> {
    let mut used = HashSet::new();
    let mut out = Vec::new();
    for (ty, payload) in kept {
        let base = match (&ty, &payload) {
            (Type::Lit(Literal::Str(s)), _) => to_enum_variant(s),
            (Type::Lit(Literal::Int(n)), _) => number_literal_pascal(*n as f64),
            // A record is named as written, where it reads as the
            // `Object` of its values, and a list by the name of its
            // elements, whatever they read as.
            (Type::Named(r), Some(p))
                if r.path
                    .segments
                    .last()
                    .is_some_and(|n| n.ends_with("Record"))
                    && p.to_string().starts_with("Object") =>
            {
                shared::arm_name(&ty)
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
            view: is_view(&ty) && payload.as_ref().is_some_and(|p| p.to_string() == "Object"),
            ty,
            payload,
        });
    }
    out
}

/// `arms`, each type once: a number literal beside another kind of arm a
/// number, and a boolean literal a boolean.
fn normal(arms: Vec<Type>) -> Vec<Type> {
    let ints = arms.iter().all(|a| matches!(a, Type::Lit(Literal::Int(_))));
    let mut out: Vec<Type> = Vec::new();
    for a in arms {
        let a = match a {
            Type::Lit(Literal::Int(_)) if !ints => Type::Scalar(Scalar::F64),
            Type::Lit(Literal::Bool(_)) => Type::Scalar(Scalar::Bool),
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
        Type::Named(_) => Some(shared::arm_name(e)),
        Type::Str | Type::StrBox => Some("String".into()),
        // An element that is one of several is any value by name.
        Type::Union(_) | Type::Nullable(..) | Type::Buffer => Some("JsValue".into()),
        _ => None,
    }
}

/// Whether `arms` are integer literals alone that fit 32 bits: a C-style
/// enum.
pub(crate) fn integers(arms: &[Type]) -> bool {
    let values: Option<Vec<i64>> = arms
        .iter()
        .map(|a| match a {
            Type::Lit(Literal::Int(n)) => Some(*n),
            _ => None,
        })
        .collect();
    let Some(values) = values else { return false };
    let fits = |lo: i64, hi: i64| values.iter().all(|v| (lo..=hi).contains(v));
    !values.is_empty() && (fits(0, u32::MAX.into()) || fits(i32::MIN.into(), i32::MAX.into()))
}

/// The name of the arm `a`, as the shared naming spells it but for the
/// JS names of a promise and a function.
fn arm_name(a: &Type) -> String {
    match a {
        Type::Future(..) => "Promise".into(),
        Type::Fn(_) => "Function".into(),
        Type::Array(e) | Type::ArrBox(e) => format!("{}Array", element_arm_name(e)),
        a => shared::arm_name(a),
    }
}

/// [`arm_name`] of a list's element, which names the empties it holds:
/// a list of `f64!` is no list of `f64`. A `buffer` is named for the
/// two classes it is one of.
fn element_arm_name(e: &Type) -> String {
    match e {
        Type::Nullable(e, true) => format!("{}OrNull", element_arm_name(e)),
        Type::Nullable(e, false) => format!("{}OrUnit", element_arm_name(e)),
        Type::Buffer => "ArrayBufferOrArrayBufferView".into(),
        e => arm_name(e),
    }
}

/// The name of a union by its arms, as the shared naming spells each.
/// One over [`NAME_LIMIT`] characters keeps its leading arms, the first
/// two whatever their length, and counts the rest.
pub(crate) fn spelled(arms: &[&Type]) -> String {
    let strings = arms.iter().any(|a| matches!(a, Type::Lit(Literal::Str(_))));
    // A word names its arms once, but a `buffer`'s, which is no class
    // `Buffer` beside it.
    let mut names: Vec<(String, bool, bool)> = Vec::new();
    for a in arms {
        let name = (
            arm_name(a),
            strings && matches!(a, Type::Str | Type::StrBox),
            matches!(a, Type::Buffer),
        );
        if !names.contains(&name) {
            names.push(name);
        }
    }
    let full = shared::enum_name(names.iter().map(|(n, other, _)| (n.as_str(), *other)));
    let len = |s: &str| s.chars().count();
    let named = names.iter().filter(|a| !a.1).map(|a| a.0.as_str());
    let named: Vec<&str> = named.collect();
    if len(&full) <= NAME_LIMIT || named.len() < 3 {
        return full;
    }
    let mut keep = 2;
    let mut kept = len(named[0]) + 2 + len(named[1]);
    for arm in &named[2..] {
        kept += 2 + len(arm);
        if kept > NAME_KEPT {
            break;
        }
        keep += 1;
    }
    let rest = named.len() - keep;
    let short = format!("{}Or{rest}More", named[..keep].join("Or"));
    match len(&short) < len(&full) {
        true => short,
        false => full,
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
        _ => to_pascal_case(&head),
    }
}

#[cfg(test)]
mod tests {
    use crate::{rust, GenerateOptions};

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
        GenerateOptions::new()
            .experimental_generic_mono(true)
            .fallible(true)
    }

    #[test]
    fn an_enum_that_is_an_arm_stays_one_beside_another_kind() {
        check("ir 1;\ntype Mode = \"fast\" | \"slow\";\nclass P { a(): Mode | f64; b(): Mode | Str; c(): Mode | \"z\"; }", &GenerateOptions::new(), &[
                "pub enum ModeOrF64 {\n    Mode(Mode),\n    F64(f64),\n}",
                "pub enum ModeOrStr {\n    Mode(Mode),\n    String(String),\n}",
                "pub enum ModeOrZ {\n    Fast = \"fast\",\n    Slow = \"slow\",\n    Z = \"z\",\n}",
            ]);
    }

    #[test]
    fn an_alias_of_integers_in_a_namespace_states_it() {
        check(
            "ir 1;\nnamespace N { type T = 0 | 1; f(): T; }",
            &GenerateOptions::new(),
            &["#[wasm_bindgen(private, js_namespace = \"N\")]"],
        );
    }

    #[test]
    fn a_union_parameter_is_a_binding_per_arm() {
        check("ir 1;\nclass Opts {}\nshow();\nshow(value: union str | f64);\nshow(value: union str | f64, opts: Opts);", &GenerateOptions::new(), &[
                "pub fn show();",
                "pub fn show_with_str(value: &str);",
                "pub fn show_with_f64(value: f64);",
                "pub fn show_with_str_and_opts(value: &str, opts: &Opts);",
                "pub fn show_with_f64_and_opts(value: f64, opts: &Opts);",
            ]);
    }

    #[test]
    fn an_alias_that_is_an_arm_of_a_union_parameter_is_taken_whole() {
        let ir = "ir 1;\nclass A {}\nclass B {}\nclass C {}\ntype AB = A | B;\ntype ABC = AB | C;\ndraw(image: union ABC);";
        check(
            ir,
            &GenerateOptions::new(),
            &[
                "fn __draw(image: AB);",
                "pub fn draw(image: impl ::core::convert::Into<AB>) {",
                "pub fn draw_with_c(image: &C);",
            ],
        );
        check(
            ir,
            &mono(),
            &[
                "pub fn draw(image: impl AB)",
                "pub fn draw_with_c(image: &C)",
            ],
        );
    }

    #[test]
    fn a_list_of_lists_is_named_for_what_they_hold() {
        let ir = "ir 1;\ninterface K { get a(): bool | arr<arr<f64>>; get b(): bool | Arr<arr<arr<U8>>>; get c(): bool | arr<arr<u53>>; get d(): bool | arr<arr<Any>>; get e(): f64 | arr<arr<bool>>; get f(): bool | arr<arr<fn()>>; }";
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

    #[test]
    fn a_list_of_elements_that_can_be_empty_is_named_for_the_empty() {
        let ir = "ir 1;\nclass A {}\nclass B {}\ninterface K { get a(): f64 | arr<f64!>; get b(): f64 | arr<f64?>; get c(): str | arr<A | B>; get d(): f64 | arr<arr<f64!>>; }";
        check(
            ir,
            &mono(),
            &[
                "pub fn a(this: &K) -> F64OrF64OrNullArray;",
                "pub fn b(this: &K) -> F64OrF64OrUnitArray;",
                "VecOfJsValue(Vec<JsNullable<Number>>),",
                "VecOfJsValue(Vec<JsOption<Number>>),",
                "VecOfJsValue(Vec<AOrB>),",
                "pub fn d(this: &K) -> F64OrF64OrNullArrayArray;",
                "VecOfVecOfJsValue(Vec<Array<JsNullable<Number>>>),",
            ],
        );
    }

    #[test]
    fn two_union_parameters_are_named_in_full() {
        check(
            "ir 1;\nclass A {}\nclass B {}\ncompare(one: union A | B, two: union A | B);",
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
        check("ir 1;\ninterface S { set id(value: union str | f64); }", &GenerateOptions::new(), &["#[wasm_bindgen(method, setter)]\n    pub fn set_id(this: &S, val: &str);", "#[wasm_bindgen(method, setter, js_name = \"id\")]\n    pub fn set_id_with_f64(this: &S, val: f64);"]);
    }

    #[test]
    fn a_read_union_is_an_enum_of_its_arms_declared_once() {
        let out = rust(
            "ir 1;\nclass Leaf {}\nclass A { get body(): str | Leaf; find(): (str | Leaf)!; get mode(): \"fast\" | \"slow\"; get size(): f64 | \"auto\"; }",
            &GenerateOptions::new(),
        );
        all(&out, &["pub fn body(this: &A) -> StrOrLeaf;", "pub fn find(this: &A) -> Option<StrOrLeaf>;", "#[wasm_bindgen(private)]\n#[derive(Clone, Debug)]\npub enum StrOrLeaf {\n    String(String),\n    Leaf(Leaf),\n}"]);
        assert_eq!(out.matches("pub enum StrOrLeaf").count(), 1, "{out}");
        all(&out, &["#[derive(Debug, Clone, Copy, PartialEq, Eq)]\npub enum FastOrSlow {\n    Fast = \"fast\",\n    Slow = \"slow\",\n}", "pub enum F64OrAuto {\n    F64(f64),\n    Auto = \"auto\",\n}"]);
    }

    #[test]
    fn integer_literals_alone_are_a_c_style_enum() {
        check(
            "ir 1;\ndirection(): -1 | 0 | 1;\nwide(): 0 | 4294967296;\nmixed(): \"auto\" | 0 | 1;",
            &GenerateOptions::new(),
            &[
                "pub fn mixed() -> AutoOrF64;",
                "pub fn direction() -> Neg1OrV0OrV1;",
                "pub enum Neg1OrV0OrV1 {\n    Neg1 = -1,\n    N0 = 0,\n    N1 = 1,\n}",
                "pub fn wide() -> f64;",
            ],
        );
    }

    #[test]
    fn classes_read_as_their_common_ancestor() {
        check("ir 1;\nclass Base {}\nclass A extends Base {}\nclass B extends Base {}\nclass C {}\npick(): A | B;\nany(): A | C;", &GenerateOptions::new(), &["pub fn pick() -> Base;", "pub fn any() -> AOrC;"]);
    }

    #[test]
    fn shapes_go_last_and_several_share_an_object_arm() {
        check("ir 1;\nclass Ticket {}\ninterface Opts { get a(): f64; }\ninterface Init { get b(): f64; }\npick(): Opts | Ticket;\npickAny(): Opts | Init | Ticket;\nboth(): Opts | Init;", &GenerateOptions::new(), &["#[wasm_bindgen(private, fallback)]\n#[derive(Clone, Debug)]\npub enum OptsOrTicket {\n    Ticket(Ticket),\n    Opts(Opts),\n}", "pub enum TicketOrObject {\n    Ticket(Ticket),\n    Object(Object),\n}", "pub fn both() -> Object;"]);
    }

    #[test]
    fn a_union_inside_a_type_is_erased_or_its_common_type() {
        let out = rust(
            "ir 1;\ntags(): arr<f64 | \"foo\">;\nset(mode: \"a\" | \"b\" | Str);",
            &GenerateOptions::new(),
        );
        all(
            &out,
            &["pub fn tags() -> Vec<JsValue>;", "pub fn set(mode: &str);"],
        );
        let out = rust("ir 1;\ntags(): arr<f64 | \"foo\">;", &mono());
        has(&out, "pub fn tags() -> Vec<F64OrFoo>;");
    }

    #[test]
    fn a_variable_of_a_union_is_what_its_arms_share() {
        let ir = "ir 1;\nclass A {}\ninterface S { get a(): f64; }\ninterface T { get b(): f64; }\nget mode(): \"a\" | \"b\";\nset mode(value: \"a\" | \"b\");\nget level(): (1 | 2)?;\nget pick(): (str | A)?!;\nget shape(): S | T;";
        let ir = ts_gen_abi::text::parse(ir).expect("the IR parses");
        let options = GenerateOptions::new();
        let (out, diagnostics) = crate::generate_from_ir(ir, None, |_| {}, &options).unwrap();
        all(
            &out,
            &[
                "pub static mode: String;",
                "pub static level: Option<f64>;",
                "pub static pick: Option<Nullable<JsValue>>;",
                "pub static shape: Object;",
            ],
        );
        assert!(!out.contains("pub enum"), "{out}");
        let warnings = [
            "union `str | A` has no common supertype, erased to JsValue",
            "union `S | T` of shapes can't be told apart, read as Object",
        ];
        assert_eq!(diagnostics.warnings, warnings);
    }

    #[test]
    fn a_variable_of_an_aliass_arms_is_the_aliass_enum() {
        let ir = "ir 1;\nclass A {}\ntype UM = \"a\" | A;\ntype Lits = \"x\" | \"y\";\nnamespace NS {\n  type Inner = \"i\" | \"j\";\n  get a(): \"i\" | \"j\";\n}\nget x(): (\"a\" | A)?!;\nget x2(): \"a\" | A;\nget um(): UM!;\nget l(): (\"x\" | \"y\")?;\nget i(): (\"i\" | \"j\")!;\nget q(): \"q\" | \"r\";\nfq(): \"q\" | \"r\";";
        check(
            ir,
            &GenerateOptions::new(),
            &[
                "pub static x: Option<Nullable<UM>>;",
                "pub static x2: UM;",
                "pub static um: Option<UM>;",
                "pub static l: Option<Lits>;",
                "pub static i: Option<ns::Inner>;",
                "pub static a: Inner;",
                // An enum no alias names is a callable's alone.
                "pub static q: String;",
                "pub fn fq() -> QOrR;",
            ],
        );
        check(ir, &mono(), &["pub static x: Nullable<Option<UM>>;"]);
        assert_eq!(crate::warnings(ir, &GenerateOptions::new()), "");
    }

    #[test]
    fn a_variable_of_an_alias_an_argument_takes_whole_is_what_its_arms_share() {
        // `P` and `Q` are enums an argument and a result take, `R` one
        // with an empty of its own, and `G<A>` one of no alias's name.
        let ir = "ir 1;\nclass A {}\nclass B extends A {}\nclass C extends A {}\ntype P = f64 | str;\ntype Q = B | C;\ntype R = (\"r\" | \"s\")!;\ntype G<T> = \"g\" | T;\nnamespace M {\n  type N = \"m\" | f64;\n}\nget p(): P?;\nget q(): Q;\nget r(): R;\nget g(): G<A>;\nget n(): M.N;\nfp(): P;";
        let ir = ts_gen_abi::text::parse(ir).expect("the IR parses");
        let options = GenerateOptions::new();
        let (out, diagnostics) = crate::generate_from_ir(ir, None, |_| {}, &options).unwrap();
        all(
            &out,
            &[
                "pub static p: Option<JsValue>;",
                "pub static q: A;",
                "pub static r: Option<String>;",
                "pub static g: JsValue;",
                "pub static n: JsValue;",
                "pub fn fp() -> P;",
            ],
        );
        // The first two are of the aliases `G` and `M.N`, each any value.
        let warnings = [
            "union `\"g\" | T` has no common supertype, erased to JsValue",
            "union `\"m\" | f64` has no common supertype, erased to JsValue",
            "union `f64 | str` has no common supertype, erased to JsValue",
            "union `\"g\" | A` has no common supertype, erased to JsValue",
        ];
        assert_eq!(diagnostics.warnings, warnings);
    }

    #[test]
    fn a_variable_of_a_buffer_is_any_value() {
        let ir =
            "ir 1;\ntype Bytes = buffer;\nget b(): buffer;\nget c(): buffer?;\nget d(): Bytes;";
        let ir = ts_gen_abi::text::parse(ir).expect("the IR parses");
        let options = GenerateOptions::new();
        let (out, diagnostics) = crate::generate_from_ir(ir, None, |_| {}, &options).unwrap();
        all(
            &out,
            &[
                "pub static b: JsValue;",
                "pub static c: Option<JsValue>;",
                "pub static d: JsValue;",
            ],
        );
        // No variable reads its bytes, or names the enum of its classes.
        assert!(!out.contains("pub enum Buffer"), "{out}");
        assert!(!out.contains("__ts_gen_buffer_bytes"), "{out}");
        let erased =
            "union `ArrayBuffer | ArrayBufferView` has no common supertype, erased to JsValue";
        assert_eq!(diagnostics.warnings, [erased]);
    }

    #[test]
    fn a_tuple_arm_is_the_variant_tuple() {
        check(
            "ir 1;\nclass A {}\ntype Pair = (str, f64) | str;\nfirst(): (f64, f64) | A;\nsecond(): Pair;",
            &GenerateOptions::new(),
            &[
                "pub enum TupleOrA {",
                "Tuple(ArrayTuple<(Number, Number)>),",
                "Tuple(ArrayTuple<(JsString, Number)>),",
            ],
        );
    }

    #[test]
    fn shapes_sharing_an_object_arm_are_warned_of_once_for_the_enum() {
        let ir = "ir 1;\nclass Ticket {}\ninterface Opts { get a(): f64; }\ninterface Init { get b(): f64; }\ninterface More { get c(): f64; }\ntype Named = Opts | Init | str;\nfirst(): Opts | Init | Ticket;\nsecond(): Init | More | Ticket;\nthird(): Named;";
        let said = crate::warnings(ir, &GenerateOptions::new());
        let lines = [
            "`Opts`, `Init`, `More` in one union can't be told apart at runtime; they share one `Object` arm of `TicketOrObject`",
            "`Opts`, `Init` in one union can't be told apart at runtime; they share one `Object` arm of `StrOrObject`",
        ];
        assert_eq!(said, lines.join("\n"));
    }

    #[test]
    fn an_enum_named_for_its_alias_tells_of_its_shapes_read_or_not() {
        let ir = "ir 1;\ninterface A { get a(): f64; }\ninterface B { get b(): f64; }\ntype Choice = \"none\" | A | B;\ntype Unread = \"auto\" | A | B;\nchoice(): Choice;";
        let said = crate::warnings(ir, &GenerateOptions::new());
        let lines = [
            "`A`, `B` in one union can't be told apart at runtime; they share one `Object` arm of `Choice`",
            "`A`, `B` in one union can't be told apart at runtime; they share one `Object` arm of `Unread`",
        ];
        assert_eq!(said, lines.join("\n"));
    }

    #[test]
    fn a_union_is_spelled_once_inside_its_namespace_and_out() {
        let ir = "ir 1;\nnamespace ns { class V {}\n inside(x: arr<arr<V | f64>>); }\noutside(x: arr<arr<ns.V | f64>>);";
        let said = crate::warnings(ir, &GenerateOptions::new());
        assert_eq!(
            said,
            "union `ns.V | f64` has no common supertype, erased to JsValue"
        );
    }

    #[test]
    fn a_long_name_keeps_its_leading_arms_and_counts_the_rest() {
        check("ir 1;\ncode(): \"server_error\" | \"rate_limit_exceeded\" | \"invalid_prompt\" | \"vector_store_timeout\" | \"invalid_image\" | \"invalid_image_format\" | \"invalid_base64_image\";", &GenerateOptions::new(), &["pub fn code() -> ServerErrorOrRateLimitExceededOrInvalidPromptOr4More;"]);
    }

    #[test]
    fn a_name_taken_is_numbered() {
        check(
            "ir 1;\nclass StrOrF64 {}\nread(): str | f64;",
            &GenerateOptions::new(),
            &["pub fn read() -> StrOrF642;"],
        );
    }

    #[test]
    fn a_type_argument_is_named_by_its_literals_and_a_list_by_its_alias() {
        check(
            "ir 1;\ntype M = \"a\" | \"b\";\nclass Mark {}\ntype Part = Mark | str;\ninterface B<U in (M | \"e\", M)> { get u(): U; }\ninterface R { get to(): Mark | str | arr<Mark | str>; }\nuse(b: B<M | \"e\">);\nmaybe(values: arr<(\"x\" | \"y\")!>): arr<(\"x\" | \"y\")!>;",
            &mono(),
            &[
                "(b: &B<AOrBOrE>)",
                "pub fn to(this: &R) -> MarkOrStrOrPartArray;",
                "VecOfPart(",
                "(values: &[Nullable<XOrY>]) -> Vec<Option<XOrY>>;",
            ],
        );
    }

    #[test]
    fn a_union_read_as_one_type_for_want_of_a_common_one_is_warned_of() {
        let ir = "ir 1;\nclass A {}\nclass B {}\ninterface S { get a(): f64; }\ninterface T { get b(): f64; }\nf(a: arr<A | B>, b: arr<S | T>): A | B;";
        let out = rust(ir, &GenerateOptions::new());
        has(&out, "pub fn f(a: &[JsValue], b: &[Object]) -> AOrB;");
        let said = crate::warnings(ir, &GenerateOptions::new());
        let lines = [
            "union `A | B` has no common supertype, erased to JsValue",
            "union `S | T` of shapes can't be told apart, read as Object",
        ];
        assert_eq!(said, lines.join("\n"));
    }

    #[test]
    fn a_typed_array_arm_is_named_for_its_class() {
        check(
            "ir 1;\ntype X = i16[] | arr<i16> | f64;\nx(): X;\ny(): u8[] | str;\nz(): arr<i8[]> | bool;",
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
            "ir 1;\na(): i53 | u53 | bool;\nb(): arr<u53> | bool;",
            &GenerateOptions::new(),
            &[
                "SafeI64(::wasm_bindgen::SafeInteger<i64>),\n    SafeU64(::wasm_bindgen::SafeInteger<u64>),",
                "VecOfSafeU64(Vec<::wasm_bindgen::SafeInteger<u64>>),",
            ],
        );
    }

    #[test]
    fn a_buffer_arm_is_a_word_of_its_own_beside_a_class_named_buffer() {
        let ir = "ir 1;\nclass Buffer { get n(): f64; }\ninterface O { get v(): buffer | str | Buffer; }\n\
                  other(): buffer | str;\ntake(p: union buffer | str | Buffer);\n\
                  lists(): arr<buffer> | str;\nnested(): arr<arr<buffer>> | f64;";
        let items = [
            "pub fn v(this: &O) -> BufferOrStrOrBuffer;",
            "pub fn other() -> BufferOrStr;",
            "pub fn take_with_buffer(p: &Buffer);",
            // A list of buffers is named for the two classes one is.
            "pub fn lists() -> ArrayBufferOrArrayBufferViewArrayOrStr;",
            "pub fn nested() -> ArrayBufferOrArrayBufferViewArrayArrayOrF64;",
            "VecOfVecOfJsValue(Vec<Array>),",
        ];
        check(ir, &GenerateOptions::new(), &items);
        check(
            ir,
            &GenerateOptions::new(),
            &["pub fn take_with_str(p: &str);"],
        );
        check(ir, &mono(), &items);
        check(ir, &mono(), &["VecOfJsValue(Vec<Buffer2>),"]);
    }
}
