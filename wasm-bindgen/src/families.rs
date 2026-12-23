//! Associated types under mono (IR.md §13).
//!
//! The IR tabulates a type that varies with an `in`-bounded parameter as
//! an associated type, one row per element of the bound. Rust reads it
//! through a trait bounding the parameter, with one impl per element.
//! Interfaces passing the parameter on to a parent form a family: one that
//! reads no associated type its parent's trait lacks shares that trait,
//! and one that does gets its own, extending the parent's, so a helper
//! bounded by the base trait takes every member of the family.

use std::collections::HashMap;

use proc_macro2::TokenStream;
use quote::quote;
use ts_gen_abi::ir::{Assoc, Bound, Class, Decl, Ir, Meta, Type, TypeParam, TypeRef};
use ts_gen_abi::key::Keys;
use ts_gen_abi::resolve::{Context, Location, TypeDecl};

use crate::names::{cased, ident, At};
use crate::naming::{rustify, Kind};
use crate::types::{Pos, Unbound};
use crate::Gen;

/// A family member's parameter, and the trait bounding it.
pub(crate) struct Family {
    pub param: String,
    pub bound: syn::Ident,
    /// The associated types of the trait and of those it extends, as the
    /// member reads them: through its own parameter.
    assoc: Vec<Assoc>,
}

impl Family {
    /// What `p` is where nothing gives it: the bound's first element for
    /// the family's parameter, the constraint every element is assignable
    /// to, else its declared default.
    pub(crate) fn default<'p>(family: Option<&Family>, p: &'p TypeParam) -> Option<&'p Type> {
        match (&p.bound, family) {
            (Some(Bound::In(elements)), Some(f)) if f.param == p.name => elements.first(),
            _ => p.default.as_ref(),
        }
    }

    /// `p` as a helper or an import declares it: bounded by the trait
    /// where it is the family's parameter, beside `abi`.
    pub(crate) fn declared(
        family: Option<&Family>,
        p: &TypeParam,
        abi: TokenStream,
    ) -> TokenStream {
        let id = cased(Kind::Type, &p.name);
        match family.filter(|f| f.param == p.name).map(|f| &f.bound) {
            Some(bound) if abi.is_empty() => quote! { #id: #bound },
            Some(bound) => quote! { #id: #abi + #bound },
            None if abi.is_empty() => quote! { #id },
            None => quote! { #id: #abi },
        }
    }

    /// The associated types the parameter is read through, as a signature
    /// spells them: `U::Plural`.
    pub(crate) fn projections(&self) -> impl Iterator<Item = TokenStream> + '_ {
        let param = cased(Kind::Type, &self.param);
        self.assoc.iter().map(move |a| {
            let name = cased(Kind::Type, &a.name);
            quote! { #param::#name }
        })
    }
}

/// A trait of associated types, emitted after the interface introducing it.
struct Trait {
    name: String,
    parent: Option<String>,
    owner: Location,
    assoc: Vec<String>,
    /// Each element, with its row of each associated type the trait adds.
    impls: Vec<(Type, Vec<(String, Type)>)>,
}

pub(crate) struct Families<'a> {
    /// What tells one element of a bound from another, however spelled.
    keys: Keys<'a>,
    members: HashMap<Location, Family>,
    traits: Vec<Trait>,
}

fn classes<'a>(items: &'a [Decl], at: &At<'a>, out: &mut Vec<(Location, &'a Class)>) {
    for d in items {
        match d {
            Decl::Class(c) => out.push((at.loc(&c.name), c)),
            Decl::Namespace(n) => classes(&n.items, &at.inside(&n.name), out),
            Decl::Module(m) => {
                let inner = At {
                    module: Some(&m.spec),
                    ns: Vec::new(),
                };
                classes(&m.items, &inner, out)
            }
            _ => {}
        }
    }
}

impl<'a> Families<'a> {
    /// The families of `ir`, which only a mono reading has.
    pub(crate) fn new(ir: &'a Ir, libs: &[&'a Ir], mono: bool) -> Families<'a> {
        let mut families = Families {
            keys: Keys::with_libs(ir, libs),
            members: HashMap::new(),
            traits: Vec::new(),
        };
        let mut all = Vec::new();
        if mono {
            classes(&ir.items, &At::default(), &mut all);
        }
        all.sort_by(|(a, _), (b, _)| (&a.module, &a.path).cmp(&(&b.module, &b.path)));
        for (loc, c) in all {
            families.visit(&loc, c, &mut Vec::new());
        }
        families
    }

    /// The trait bounding the parameter of `c`, after its parents'.
    fn visit(&mut self, loc: &Location, c: &'a Class, stack: &mut Vec<Location>) -> Option<String> {
        if let Some(f) = self.members.get(loc) {
            return Some(f.bound.to_string());
        }
        if stack.contains(loc) {
            return None;
        }
        let (param, bound) = c.tparams.iter().find_map(|p| match &p.bound {
            Some(Bound::In(bound)) => Some((&p.name, bound)),
            _ => None,
        })?;
        // The parent the parameter is passed on to, and its trait.
        stack.push(loc.clone());
        let cx = loc.context();
        let mut parent = None;
        for r in &c.extends {
            let passed = r.args.contains(&Type::named([param]));
            let own = passed && self.keys.symbols.lib_of(&r.path, &cx).is_none();
            if let (true, Some((at, TypeDecl::Class(p)))) =
                (own, self.keys.symbols.resolve_decl(&r.path, &cx))
            {
                parent = parent.or_else(|| self.visit(&at, p, stack));
            }
        }
        stack.pop();
        let inherited = self.closure(parent.as_deref());
        let own = |a: &&Assoc| a.param == *param && !inherited.contains(&a.name);
        let own: Vec<&Assoc> = c.assoc.iter().filter(own).collect();
        let names: Vec<String> = own.iter().map(|a| a.name.clone()).collect();
        let rows = |element: &Type| {
            let row = |a: &&Assoc| Some((a.name.clone(), a.row(element)?.clone()));
            (element.clone(), own.iter().filter_map(row).collect())
        };
        let impls: Vec<(Type, Vec<(String, Type)>)> = bound.iter().map(rows).collect();
        // Another family's trait of the same associated types, in the same
        // namespace, agreeing on each element both take.
        let beside = |t: &Trait| {
            let ns = |l: &Location| l.path[..l.path.len() - 1].to_vec();
            t.owner.module == loc.module && ns(&t.owner) == ns(loc)
        };
        let agrees = |t: &Trait| {
            let agree = |(element, rows): &(Type, Vec<(String, Type)>)| {
                let theirs = t.impls.iter().find(|(e, _)| e == element);
                theirs.is_none_or(|(_, theirs)| rows.iter().all(|r| theirs.contains(r)))
            };
            let same = t.assoc.len() == names.len() && names.iter().all(|n| t.assoc.contains(n));
            t.parent.is_none() && same && impls.iter().all(agree)
        };
        let shared = match parent {
            None => self.traits.iter_mut().find(|t| beside(t) && agrees(t)),
            Some(_) => None,
        };
        let name = match (own.is_empty(), shared) {
            (true, _) => parent?,
            (false, Some(t)) => {
                for i in impls {
                    if !t.impls.iter().any(|(e, _)| *e == i.0) {
                        t.impls.push(i);
                    }
                }
                t.name.clone()
            }
            (false, None) => {
                // Classes that case alike are apart by number.
                let base = format!("{}{param}", rustify(Kind::Type, &c.name));
                let numbered = (2..).map(|n| format!("{base}{n}"));
                let mut candidates = std::iter::once(base.clone()).chain(numbered);
                let taken =
                    |name: &String| self.traits.iter().any(|t| beside(t) && t.name == *name);
                let name = candidates.find(|name| !taken(name)).unwrap_or(base);
                self.traits.push(Trait {
                    name: name.clone(),
                    parent,
                    owner: loc.clone(),
                    assoc: names,
                    impls,
                });
                name
            }
        };
        let read = |name: String| Assoc {
            meta: Meta::default(),
            name,
            param: param.clone(),
            rows: Vec::new(),
        };
        let family = Family {
            param: param.clone(),
            bound: ident(&name),
            assoc: self.closure(Some(&name)).into_iter().map(read).collect(),
        };
        self.members.insert(loc.clone(), family);
        Some(name)
    }

    /// The associated types of the trait `name` and of those it extends.
    fn closure(&self, name: Option<&str>) -> Vec<String> {
        let mut out = Vec::new();
        let mut next = name;
        while let Some(t) = next.and_then(|n| self.traits.iter().find(|t| t.name == n)) {
            out.extend(t.assoc.iter().cloned());
            next = t.parent.as_deref();
        }
        out
    }
}

impl<'a> Gen<'a> {
    /// The family the class at `loc` is a member of.
    pub(crate) fn family(&self, loc: &Location) -> Option<&Family> {
        self.families.members.get(loc)
    }

    /// Inside `c`, declared at `at`: its own scope, and the associated
    /// types its parents declare, which a family member reads through its
    /// own parameter.
    pub(crate) fn class_cx<'c>(&'c self, c: &'c Class, at: &At<'c>) -> Context<'c> {
        let mut cx = at.cx().with_class(c);
        let family = self.family(&at.loc(&c.name));
        cx.assoc.extend(family.iter().flat_map(|f| &f.assoc));
        cx
    }

    /// The associated type `a`, read in `cx`: through the trait of its
    /// parameter where that is a family's, else as its first row, the
    /// bound's.
    pub(crate) fn assoc(
        &self,
        a: &Assoc,
        cx: &Context<'_>,
        at: &At<'_>,
        pos: Pos,
    ) -> Result<TokenStream, Unbound> {
        let family = |p: &&&TypeParam| matches!(p.bound, Some(Bound::In(_)));
        let family = cx.bounds.iter().find(family).map(|p| &p.name);
        if self.options.experimental_generic_mono && family == Some(&a.param) {
            let (param, name) = (cased(Kind::Type, &a.param), cased(Kind::Type, &a.name));
            return Ok(quote! { #param::#name });
        }
        match a.rows.first() {
            Some((_, row)) => self.ty(row, cx, at, pos),
            None => Err("an associated type with no row".into()),
        }
    }

    /// The row of `a`, an associated type of the class `inside` is the
    /// context of, for the argument `arg` as `cx` reads it.
    pub(crate) fn row<'r>(
        &self,
        a: &'r Assoc,
        inside: &Context<'_>,
        arg: &Type,
        cx: &Context<'_>,
    ) -> Option<&'r Type> {
        let keys = &self.families.keys;
        let arg = keys.ty(arg, cx);
        let of = |(element, _): &&(Type, Type)| keys.ty(element, inside) == arg;
        a.rows.iter().find(of).map(|(_, row)| row)
    }

    /// The first parent of `c` where it is a family member, as `c`, the
    /// type `path`, instantiates it, and the `Deref` to it. wasm-bindgen
    /// builds only the first parent from a `JsValue`, at its defaults, so
    /// the instantiation is stated.
    pub(crate) fn family_parent(
        &self,
        c: &Class,
        path: &TokenStream,
        cx: &Context<'_>,
        at: &At<'_>,
    ) -> Option<(TokenStream, TokenStream)> {
        let first = c.extends.first()?;
        let (parent, _) = self.symbols.resolve_decl(&first.path, cx)?;
        self.family(&parent)?;
        let bare = Type::Named(TypeRef {
            path: first.path.clone(),
            args: Vec::new(),
        });
        let parent = self.ty(&bare, cx, at, Pos::Ret).ok()?;
        let args = first.args.iter();
        let args = args.map(|a| self.ty(a, cx, at, Pos::Param));
        let args: Vec<TokenStream> = args.collect::<Result<_, _>>().ok()?;
        let params = c.tparams.iter().map(|p| cased(Kind::Type, &p.name));
        let generics = (!c.tparams.is_empty()).then(|| quote! { <#(#params),*> });
        let deref = quote! {
            impl #generics ::core::ops::Deref for #path {
                type Target = #parent<#(#args),*>;
                fn deref(&self) -> &#parent<#(#args),*> {
                    JsCast::unchecked_ref(self)
                }
            }
        };
        Some((quote! { #parent::<#(#args),*> }, deref))
    }

    /// The traits the class at `loc` introduces, each with an impl per
    /// element of the bounds it is read at.
    pub(crate) fn family_traits(
        &self,
        loc: &Location,
        cx: &Context<'_>,
        at: &At<'_>,
    ) -> TokenStream {
        let abi = quote! {
            ::wasm_bindgen::convert::IntoWasmAbi
                + ::wasm_bindgen::convert::FromWasmAbi
                + ::wasm_bindgen::convert::OptionIntoWasmAbi
                + ::wasm_bindgen::convert::OptionFromWasmAbi
        };
        let mut out = Vec::new();
        for t in self.families.traits.iter().filter(|t| t.owner == *loc) {
            let name = ident(&t.name);
            let parent = t.parent.as_deref().map(ident).into_iter();
            let assoc = t.assoc.iter().map(|a| cased(Kind::Type, a));
            out.push(quote! {
                pub trait #name #(: #parent)* {
                    #(type #assoc: #abi;)*
                }
            });
            // Two elements that are one enum have one impl.
            let mut implemented = Vec::new();
            for (element, rows) in &t.impls {
                let element = self.ty(element, cx, at, Pos::Param);
                let row = |(a, row): &(String, Type)| {
                    let (a, row) = (cased(Kind::Type, a), self.ty(row, cx, at, Pos::Param).ok()?);
                    Some(quote! { type #a = #row; })
                };
                let rows: Option<Vec<TokenStream>> = rows.iter().map(row).collect();
                let (Ok(element), Some(rows)) = (element, rows) else {
                    continue;
                };
                if !implemented.contains(&element.to_string()) {
                    implemented.push(element.to_string());
                    out.push(quote! { impl #name for #element { #(#rows)* } });
                }
            }
        }
        quote! { #(#out)* }
    }
}

#[cfg(test)]
mod tests {
    use crate::{rust, GenerateOptions};

    const FAMILY: &str = r#"ir 1;
enum TimeUnit { @js("hour") Hour; @js("minute") Minute; }
type Minute = "minute";
enum HourOrMinuteOrDay { @js("hour") Hour; @js("minute") Minute; @js("day") Day; }
enum DaysOrHoursOrMinutes { @js("days") Days; @js("hours") Hours; @js("minutes") Minutes; }
enum HoursOrMinutes { @js("hours") Hours; @js("minutes") Minutes; }
enum NoneOrDays { @js("none") None; @js("days") Days; }
enum NoneOrHours { @js("none") None; @js("hours") Hours; }
interface Rounding<U in (HourOrMinuteOrDay, TimeUnit, Minute)> {
  type Plural = match U { HourOrMinuteOrDay => DaysOrHoursOrMinutes, TimeUnit => HoursOrMinutes, Minute => "minutes" };
  @js(object) new();
  get unit(): Plural?;
  set unit(value: Plural);
}
interface Stepped<S in (TimeUnit, Minute)> extends Rounding<S> {
  @js(object) new();
  get step(): S?;
  set step(value: S);
}
interface Bounded<U in (HourOrMinuteOrDay, TimeUnit)> extends Rounding<U> {
  type Most = match U { HourOrMinuteOrDay => NoneOrDays, TimeUnit => NoneOrHours };
  get most(): Most;
}
interface Both extends Stepped<TimeUnit> { @js(object) new(); }
interface Picked<U in (TimeUnit, Minute)> {
  type Plural = match U { TimeUnit => HoursOrMinutes, Minute => "minutes" };
  now(): Plural;
}
"#;

    fn mono() -> String {
        let options = GenerateOptions::new().experimental_generic_mono(true);
        rust(FAMILY, &options)
    }

    #[track_caller]
    fn has(out: &str, items: &[&str]) {
        let flat = |s: &str| s.split_whitespace().collect::<Vec<_>>().join(" ");
        for item in items {
            assert!(flat(out).contains(&flat(item)), "no `{item}` in:\n{out}");
        }
    }

    #[test]
    fn an_associated_type_reads_through_a_trait_of_its_parameter() {
        has(
            &mono(),
            &[
                "pub type Rounding<U = HourOrMinuteOrDay>;",
                "pub fn unit<U: RoundingU>(this: &Rounding<U>) -> Option<U::Plural>
                 where Option<U::Plural>: ::wasm_bindgen::convert::FromWasmAbi;",
                "pub fn set_unit<U: RoundingU>(this: &Rounding<U>, val: U::Plural)
                 where U::Plural: ::wasm_bindgen::convert::IntoWasmAbi;",
                "impl<U: ::wasm_bindgen::convert::IntoWasmAbi + RoundingU> RoundingBuilder<U> {
                 pub fn unit(self, val: U::Plural) -> Self {",
                "impl Rounding<HourOrMinuteOrDay> { #[doc = \" Construct a new [`Rounding`].\"] pub fn new() -> Self {",
                "pub trait RoundingU { type Plural: ::wasm_bindgen::convert::IntoWasmAbi",
                "impl RoundingU for HourOrMinuteOrDay { type Plural = DaysOrHoursOrMinutes; }",
                "impl RoundingU for TimeUnit { type Plural = HoursOrMinutes; }",
            ],
        );
    }

    #[test]
    fn erased_an_associated_type_is_its_first_row() {
        let out = rust(FAMILY, &GenerateOptions::new());
        has(&out, &["pub fn unit<U: ::wasm_bindgen::JsGeneric>(this: &Rounding<U>) -> Option<DaysOrHoursOrMinutes>;"]);
        assert!(!out.contains("trait"), "{out}");
    }

    #[test]
    fn a_child_passing_its_parameter_on_reads_through_the_parents_trait() {
        has(
            &mono(),
            &[
                "(extends = Object , extends = Rounding :: < S > , no_deref , is_type_of",
                "pub type Stepped<S = TimeUnit>;",
                "impl<S> ::core::ops::Deref for Stepped<S> { type Target = Rounding<S>;",
                "pub fn step<S: RoundingU>(this: &Stepped<S>) -> Option<S>",
                "impl<S: ::wasm_bindgen::convert::IntoWasmAbi + RoundingU> SteppedBuilder<S> {
                 pub fn unit(self, val: S::Plural) -> Self {",
            ],
        );
    }

    #[test]
    fn a_child_adding_an_associated_type_extends_the_parents_trait() {
        has(
            &mono(),
            &[
                "pub fn most<U: BoundedU>(this: &Bounded<U>) -> U::Most
                 where U::Most: ::wasm_bindgen::convert::FromWasmAbi;",
                "pub trait BoundedU: RoundingU { type Most:",
                "impl BoundedU for TimeUnit { type Most = NoneOrHours; }",
            ],
        );
    }

    #[test]
    fn an_instantiation_reads_the_row_of_its_argument() {
        has(
            &mono(),
            &[
                "extends = Stepped :: < TimeUnit > , extends = Rounding < TimeUnit > , no_deref",
                "impl ::core::ops::Deref for Both { type Target = Stepped<TimeUnit>;",
                "impl BothBuilder { pub fn unit(self, val: HoursOrMinutes) -> Self {",
                "pub fn step(self, val: TimeUnit) -> Self {",
            ],
        );
    }

    #[test]
    fn a_family_reading_alike_shares_the_trait_and_adds_its_elements() {
        let out = mono();
        has(
            &out,
            &["pub fn now<U: RoundingU>(this: &Picked<U>) -> U::Plural"],
        );
        assert!(!out.contains("trait PickedU"), "{out}");
    }
}
