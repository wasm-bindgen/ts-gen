//! Type parameters: the ones a binding declares and what it asks of
//! them, the arguments a reference gives a generic type, the ones a
//! parameter hoists to the binding, and how a binding reads the
//! parameters no argument of it infers.
//!
//! A type parameter no argument names once lowered would have to be
//! named at every call. Such a binding is read twice: plainly, with the
//! parameter at its default, and as a `_typed` twin that keeps it for the
//! caller to name (CONVENTIONS.md, "Uninferrable method type parameters").

use std::collections::{HashMap, HashSet};

use proc_macro2::TokenStream;
use quote::{quote, ToTokens};
use ts_gen_abi::ir::{
    Base, Bound, Class, Decl, Member, MemberKind, Path, Type, TypeParam, TypeRef,
};
use ts_gen_abi::keyed;
use ts_gen_abi::naming::is_dictionary;
use ts_gen_abi::resolve::{Context, Target, TypeDecl};

use crate::callables::{names, Function};
use crate::families::Family;
use crate::names::{cased, reserved, At};
use crate::naming::{rustify, Kind, LocalScope, Suffix};
use crate::overloads::{Arg, Variant};
use crate::sequences::is_js_value;
use crate::types::{Pos, Unbound};
use crate::{Gen, PromiseReturns};

/// The IR a function's signature was lowered from.
pub(crate) struct Signature<'s> {
    /// Its JS arguments: its parameters after `this`, in order.
    pub(crate) args: &'s [Arg],
    pub(crate) result: &'s Type,
    /// It is called: a promise it hands back is one a caller awaits.
    pub(crate) called: bool,
    /// The member's own type parameters.
    pub(crate) own: &'s [TypeParam],
    /// The type parameters its parameters hoisted.
    pub(crate) fresh: &'s [TypeParam],
    /// The family its type's parameter is bounded by, under mono.
    pub(crate) family: Option<&'s Family>,
    pub(crate) cx: &'s Context<'s>,
    pub(crate) at: &'s At<'s>,
}

/// The type parameters a binding's parameters hoist, named past the ones
/// it declares already.
pub(crate) struct Fresh {
    taken: LocalScope,
    pub(crate) params: Vec<TypeParam>,
}

/// A variant read with some of its type parameters given.
pub(crate) struct Reading {
    member: Member,
    name: String,
    args: Vec<Arg>,
    whole: bool,
}

impl Reading {
    pub(crate) fn variant(&self) -> Variant<'_> {
        Variant {
            member: &self.member,
            name: self.name.clone(),
            args: self.args.clone(),
            whole: self.whole,
        }
    }
}

/// The name `r` is, where it is one bare name: as a type parameter is
/// written.
fn bare(r: &TypeRef) -> Option<&str> {
    match &r.path.segments[..] {
        [name] if r.path.base == Base::Lexical && r.args.is_empty() => Some(name),
        _ => None,
    }
}

/// The type parameter a bare name refers to.
fn param_of<'p>(r: &TypeRef, params: &'p [TypeParam]) -> Option<&'p TypeParam> {
    params.iter().find(|p| bare(r) == Some(&p.name))
}

/// Whether `t` names one of `params`.
pub(crate) fn mentions(t: &Type, params: &[TypeParam]) -> bool {
    let mut found = false;
    t.walk(&mut |t| found |= matches!(t, Type::Named(r) if param_of(r, params).is_some()));
    found
}

/// The type parameters of `m` its signature names. One it never names
/// is declared by no binding, and shadows no type.
pub(crate) fn named(m: &Member) -> impl Iterator<Item = &TypeParam> {
    let bounds = m.tparams.iter().flat_map(|p| match &p.bound {
        Some(Bound::Subtype(t) | Bound::KeyOf(t)) => std::slice::from_ref(t),
        Some(Bound::In(of)) => of,
        None => &[],
    });
    let defaults = m.tparams.iter().filter_map(|p| p.default.as_ref());
    let types = m.params.iter().map(|p| &p.ty).chain([&m.result]);
    let types: Vec<&Type> = types.chain(bounds).chain(defaults).collect();
    let named = move |p: &&TypeParam| types.iter().any(|t| mentions(t, std::slice::from_ref(*p)));
    m.tparams.iter().filter(named)
}

/// `cx` inside `m`: among the type parameters [`named`] gives.
pub(crate) fn inside<'c>(cx: &Context<'c>, m: &'c Member) -> Context<'c> {
    let mut cx = cx.clone();
    for p in named(m) {
        cx.tparams.push(&p.name);
        cx.bounds.push(p);
    }
    cx
}

/// `t` with each parameter `given` maps replaced.
pub(crate) fn substituted(t: &Type, given: &HashMap<&str, Type>) -> Type {
    t.map_named(&|r| bare(r).and_then(|name| given.get(name).cloned()))
}

/// Names apart the type parameters Rust would read as one name: one
/// cased as the type it is declared in, a class's own or its member's,
/// which Rust reads inside the type as the parameter, leaving the type
/// none, takes a free letter; and one cased as a parameter in scope
/// before it is numbered (`<T, _T>` is `<T, T2>`), the first declared
/// keeping the name, as is one cased as a name the output spells bare
/// (`<array>` is `<Array2>`), which it would shadow. The IR is renamed,
/// so every binding reads one name, the same cased and as an identifier.
pub(crate) fn apart(items: &mut [Decl]) {
    for d in items {
        match d {
            Decl::Namespace(n) => apart(&mut n.items),
            Decl::Module(m) => apart(&mut m.items),
            Decl::Class(c) => {
                let mut taken = read(&c.tparams, &c.members, class_types(c));
                let scope = declared(&mut c.tparams, Some(&c.name), &[], &mut taken);
                for (from, to) in &scope.renames {
                    let parents = c.extends.iter_mut().chain(&mut c.implements);
                    let parents = parents.flat_map(|r| &mut r.args);
                    parents.for_each(|t| rename(t, from, to));
                    for a in &mut c.assoc {
                        if a.param == *from {
                            a.param = to.clone();
                        }
                        for (element, t) in &mut a.rows {
                            rename(element, from, to);
                            rename(t, from, to);
                        }
                    }
                    // A member's own parameter of the name is renamed
                    // with it, and still the one the member reads.
                    c.members.iter_mut().for_each(|m| member(m, from, to));
                }
                for m in &mut c.members {
                    // Members share no parameter, so each names its own
                    // past the class's alone.
                    let mut taken = taken.clone();
                    let inner = declared(&mut m.tparams, Some(&c.name), &scope.names, &mut taken);
                    for (from, to) in &inner.renames {
                        signature(m, from, to);
                    }
                }
            }
            Decl::Member(m) => {
                let mut taken = read(&[], std::slice::from_ref(m), Vec::new());
                for (from, to) in declared(&mut m.tparams, None, &[], &mut taken).renames {
                    signature(m, &from, &to);
                }
            }
            Decl::Alias(a) => {
                let mut taken = read(&a.tparams, &[], vec![&a.ty]);
                for (from, to) in declared(&mut a.tparams, None, &[], &mut taken).renames {
                    rename(&mut a.ty, &from, &to);
                }
            }
            Decl::Enum(_) => {}
        }
    }
}

/// The type parameters of one declaration, as [`declared`] leaves them.
struct Scope {
    /// Each parameter's name in the IR and in Rust.
    names: Vec<(String, String)>,
    /// The parameters renamed, which what reads them is still to follow.
    renames: Vec<(String, String)>,
}

/// Names `ps` apart from the type `owner` they are declared in, from the
/// parameters `outer` in scope around them, from each other and from the
/// names the output spells bare, with names no Rust name in `taken` has,
/// and renames them in their own bounds and defaults. A parameter named
/// as one of `outer` is that one.
fn declared(
    ps: &mut [TypeParam],
    owner: Option<&str>,
    outer: &[(String, String)],
    taken: &mut HashSet<String>,
) -> Scope {
    let owner = owner.map(|name| rustify(Kind::Type, name));
    let mut names = outer.to_vec();
    let mut renames = Vec::new();
    for i in 0..ps.len() {
        let from = ps[i].name.clone();
        if names.iter().any(|(ir, _)| *ir == from) {
            continue;
        }
        let rust = rustify(Kind::Type, &from);
        let owned = owner.as_ref() == Some(&rust);
        // `Self` is no identifier, and names the type in its impls.
        let spelled = reserved(&rust) || rust == "Self";
        if !owned && !spelled && names.iter().all(|(_, other)| *other != rust) {
            names.push((from, rust));
            continue;
        }
        let free = |name: &String| !taken.contains(name);
        let to = match owned {
            true => {
                let letters = ('T'..='Z').chain('A'..='S').map(String::from);
                letters.chain((2..).map(|n| format!("T{n}"))).find(free)
            }
            false => (2..).map(|n| format!("{rust}{n}")).find(free),
        };
        let to = to.unwrap();
        taken.insert(to.clone());
        params(ps, &from, &to);
        names.push((to.clone(), to.clone()));
        renames.push((from, to));
    }
    Scope { names, renames }
}

/// The bare name `from` as `to` in `t`.
fn rename(t: &mut Type, from: &str, to: &str) {
    *t = t.map_named(&|r| (bare(r) == Some(from)).then(|| Type::named([to])));
}

/// The parameter `from` of `ps` as `to`, in their bounds and defaults
/// too.
fn params(ps: &mut [TypeParam], from: &str, to: &str) {
    for p in ps {
        if p.name == from {
            p.name = to.to_string();
        }
        match &mut p.bound {
            Some(Bound::Subtype(t) | Bound::KeyOf(t)) => rename(t, from, to),
            Some(Bound::In(ts)) => ts.iter_mut().for_each(|t| rename(t, from, to)),
            None => {}
        }
        p.default.iter_mut().for_each(|t| rename(t, from, to));
    }
}

/// The name `from` as `to` in what `m` takes and gives.
fn signature(m: &mut Member, from: &str, to: &str) {
    m.params
        .iter_mut()
        .for_each(|p| rename(&mut p.ty, from, to));
    rename(&mut m.result, from, to);
}

/// The name `from` as `to` throughout `m`, its own parameters too.
fn member(m: &mut Member, from: &str, to: &str) {
    params(&mut m.tparams, from, to);
    signature(m, from, to);
}

/// The types a class names outside its members: its parents' arguments
/// and the rows of its associated types.
fn class_types(c: &Class) -> Vec<&Type> {
    let parents = c.extends.iter().chain(&c.implements);
    let parents = parents.flat_map(|r| &r.args);
    let rows = c.assoc.iter().flat_map(|a| &a.rows);
    parents
        .chain(rows.flat_map(|(element, t)| [element, t]))
        .collect()
}

/// The Rust names a declaration of the parameters `ps`, the members
/// `members` and the types `types` reads where it stands: its type
/// parameters and the first segment of each path it names, cased as
/// types are.
fn read(ps: &[TypeParam], members: &[Member], types: Vec<&Type>) -> HashSet<String> {
    let mut out = HashSet::new();
    let mut ty = |t: &Type| {
        t.walk(&mut |t| match t {
            Type::Named(r) if r.path.base == Base::Lexical => {
                out.extend(
                    r.path
                        .segments
                        .first()
                        .map(|name| rustify(Kind::Type, name)),
                );
            }
            _ => {}
        })
    };
    let lists = std::iter::once(ps).chain(members.iter().map(|m| &m.tparams[..]));
    for p in lists.clone().flatten() {
        match &p.bound {
            Some(Bound::Subtype(t) | Bound::KeyOf(t)) => ty(t),
            Some(Bound::In(ts)) => ts.iter().for_each(&mut ty),
            None => {}
        }
        p.default.iter().for_each(&mut ty);
    }
    types.into_iter().for_each(&mut ty);
    for m in members {
        m.params.iter().for_each(|p| ty(&p.ty));
        ty(&m.result);
    }
    out.extend(lists.flatten().map(|p| rustify(Kind::Type, &p.name)));
    out
}

impl<'a> Gen<'a> {
    /// The type parameters `f` declares, which are those of `scope` its
    /// signature names and then the ones it hoisted, and the ABI bounds
    /// its signature needs of them. Under mono a parameter crosses as
    /// itself: into JS as an argument, by reference as the element of a
    /// slice, and from JS as the value, which an awaited one outlives.
    /// A handle crosses the same over any arguments, so only a carrier
    /// (`Option`, `Vec`) of what names a parameter is bounded, whole.
    /// Erased, only the value an `async fn` awaits is converted.
    pub(crate) fn generics(
        &self,
        scope: &[&TypeParam],
        f: &Function<'_>,
        sig: &Signature<'_>,
    ) -> (TokenStream, TokenStream) {
        // A member's own parameters stand as its signature first names
        // them, after its type's.
        let mut met: Vec<String> = Vec::new();
        for t in sig.args.iter().map(|a| &a.arm.ty).chain([sig.result]) {
            t.walk(&mut |t| {
                if let Type::Named(r) = t {
                    met.extend(bare(r).map(str::to_string));
                }
            });
        }
        let own = |p: &TypeParam| sig.own.iter().any(|own| std::ptr::eq(own, p));
        let place = |p: &&TypeParam| {
            let met = met.iter().position(|name| own(p) && *name == p.name);
            met.map_or(0, |at| at + 1)
        };
        let mut named: Vec<&TypeParam> = scope.to_vec();
        named.sort_by_key(place);
        // A hoisted parameter takes the name of one the binding left out.
        named.retain(|p| sig.fresh.iter().all(|fresh| fresh.name != p.name));
        named.extend(sig.fresh);
        named.retain(|p| f.names(&p.name));
        if named.is_empty() {
            return (quote! {}, quote! {});
        }
        let mono = self.options.experimental_generic_mono;
        let naming = |t: &TokenStream| named.iter().any(|p| names(t, &p.name));
        // A family's associated type crosses as its parameter does.
        let family = sig.family.filter(|_| mono);
        let read: Vec<String> = family
            .into_iter()
            .flat_map(Family::projections)
            .map(|p| p.to_string())
            .collect();
        let param = |t: &Type| match t {
            Type::Named(r) if !keyed::is_key(&self.symbols, t, sig.cx) => {
                let assoc = || matches!(self.symbols.resolve(&r.path, sig.cx), Some(Target::Assoc));
                match named.iter().find(|p| bare(r) == Some(&p.name)) {
                    Some(p) => Some(cased(Kind::Type, &p.name).to_token_stream()),
                    None if read.is_empty() || !assoc() => None,
                    None => {
                        let through = self.ty(t, sig.cx, sig.at, Pos::Ret).ok()?;
                        Some(through).filter(|t| read.contains(&t.to_string()))
                    }
                }
            }
            _ => None,
        };
        let from = quote! { ::wasm_bindgen::convert::FromWasmAbi };
        // Each bounded type with its bounds, in the order first met.
        let mut bounds: Vec<(TokenStream, Vec<TokenStream>)> = Vec::new();
        let mut bound = |ty: &TokenStream, by: TokenStream| {
            let at = bounds
                .iter()
                .position(|(t, _)| t.to_string() == ty.to_string());
            let at = at.unwrap_or_else(|| {
                bounds.push((ty.clone(), Vec::new()));
                bounds.len() - 1
            });
            if bounds[at].1.iter().all(|b| b.to_string() != by.to_string()) {
                bounds[at].1.push(by);
            }
        };
        let taken = f.params.iter().filter(|s| !s.receiver).zip(sig.args);
        for (_, a) in taken.filter(|(s, _)| mono && naming(&s.ty)) {
            let (core, ..) = self.symbols.empties(&a.arm.ty, sig.cx);
            let core = self.symbols.head(&core, sig.cx);
            match (param(&core), &core) {
                (Some(p), _) => bound(&p, quote! { ::wasm_bindgen::convert::IntoWasmAbi }),
                (None, Type::Array(e) | Type::ArrBox(e)) => {
                    if let Ok(e) = self.ty(e, sig.cx, sig.at, Pos::ElemArg) {
                        bound(&e, quote! { ::wasm_bindgen::convert::RefIntoWasmAbi });
                    }
                }
                _ => {}
            }
        }
        // A promise the binding hands back is awaited as the `async fn`'s:
        // one a called member returns, whose value is what it settles
        // with, and under mono any other, which holds that.
        let held = self.options.promise_returns == PromiseReturns::Promise;
        let settled = |v: &Type| self.promised(v, sig.cx, sig.at, Pos::Ret).ok();
        let (awaited, result, value) = match sig.result {
            Type::Future(v, _) if f.asyncness || held && sig.called => {
                (true, &**v, f.value.clone())
            }
            Type::Future(v, _) if held && mono && f.value.is_some() => (true, &**v, settled(v)),
            result => (false, result, f.value.clone()),
        };
        let mut widened = None;
        if let Some(value) = value.as_ref().filter(|v| naming(v)) {
            let (core, undefined, null) = self.symbols.empties(result, sig.cx);
            let core = self.symbols.head(&core, sig.cx);
            // An awaited list of them is a handle: `Gen::awaited_list`.
            let listed = !awaited && matches!(core, Type::Array(_) | Type::ArrBox(_));
            match (param(&core), undefined || null) {
                (Some(p), empty) => {
                    match (empty, undefined && null) {
                        (_, true) if mono || awaited => {
                            bound(&p, quote! { ::wasm_bindgen::convert::NullableFromWasmAbi })
                        }
                        (true, false) if mono || awaited => bound(value, from.clone()),
                        (false, _) if mono => bound(&p, from.clone()),
                        // `JsFuture` converts the value it settles with.
                        (false, _) if f.asyncness => widened = Some(p.to_string()),
                        _ => {}
                    }
                    if mono && awaited {
                        bound(&p, quote! { 'static });
                    }
                }
                (None, _) if !mono => {}
                (None, empty) if empty || listed => {
                    bound(value, from.clone());
                    if awaited {
                        bound(value, quote! { 'static });
                    }
                }
                (None, _) if awaited => {
                    for p in named.iter().filter(|p| names(value, &p.name)) {
                        let id = cased(Kind::Type, &p.name);
                        bound(&quote! { #id }, quote! { 'static });
                    }
                }
                _ => {}
            }
        }
        // A typed array a setter takes is one by reference.
        let view = |p: &TypeParam| p.bound.is_some() && sig.fresh.iter().any(|f| f.name == p.name);
        for p in sig.fresh.iter().filter(|p| mono && view(p)) {
            let by = quote! { ::wasm_bindgen::convert::RefIntoWasmAbi };
            bound(&cased(Kind::Type, &p.name).to_token_stream(), by);
        }
        let declared = named.iter().map(|p| {
            let id = cased(Kind::Type, &p.name);
            match (mono, widened.as_deref() == Some(p.name.as_str())) {
                _ if view(p) => quote! { #id: ::js_sys::TypedArray },
                (true, _) => Family::declared(family, p, quote! {}),
                (_, true) => quote! { #id: ::wasm_bindgen::JsGeneric + #from },
                (_, false) => quote! { #id: ::wasm_bindgen::JsGeneric },
            }
        });
        let generics = quote! { <#(#declared),*> };
        let bounds = bounds.iter().map(|(ty, by)| quote! { #ty: #(#by)+* });
        let bounds: Vec<_> = bounds.collect();
        match bounds.is_empty() {
            true => (generics, quote! {}),
            false => (generics, quote! { where #(#bounds),* }),
        }
    }

    /// Whether `t`, read as `arg`, is an enum of shapes alone, which Rust
    /// declares as `Object` ([one variant](CONVENTIONS.md#one-variant)):
    /// like `JsValue`, it stands for any of several types, so a parameter
    /// hoists it as it does `JsValue` (`Request<Meta, CfProperties>`,
    /// where `CfProperties` is the incoming or the outgoing shape).
    fn erased_enum(&self, t: &Type, arg: &TokenStream, cx: &Context<'_>) -> bool {
        let Type::Named(r) = t else { return false };
        arg.to_string() == "Object"
            && matches!(
                self.symbols.resolve_decl(&r.path, cx),
                Some((_, TypeDecl::Enum(_)))
            )
    }

    /// Whether `t` is any value, as an index of an open map is.
    pub(crate) fn top(&self, t: &Type, cx: &Context<'_>) -> bool {
        let erased = keyed::erased(&self.symbols, t, cx);
        matches!(self.symbols.head(&erased, cx), Type::Any)
    }

    /// Whether `t` names a type parameter in scope that an argument is
    /// left to infer: a key is given as its string, and an index by it
    /// as the type every key gives. A function with a rest parameter is
    /// the untyped `Function`, which names none.
    pub(crate) fn open(&self, t: &Type, cx: &Context<'_>) -> bool {
        let (mut open, mut untyped) = (false, 0usize);
        let erased = keyed::erased(&self.symbols, t, cx);
        erased.walk(&mut |t| match (untyped, t) {
            // The walk is outermost first: its next types are inside it.
            (0, Type::Fn(f)) if f.rest => {
                t.walk(&mut |_| untyped += 1);
                untyped -= 1;
            }
            (0, t) => open |= self.is_type_param(t, cx),
            _ => untyped -= 1,
        });
        open
    }

    /// What awaiting `value` reads where it is a list whose element names
    /// a type parameter in scope: the `Array` handle, as a `Vec<T>` is
    /// converted through an ABI no bound of `T` gives it.
    pub(crate) fn awaited_list(
        &self,
        value: &Type,
        cx: &Context<'_>,
        at: &At<'_>,
    ) -> Result<Option<TokenStream>, Unbound> {
        let (core, undefined, null) = self.symbols.empties(value, cx);
        let core = self.symbols.head(&core, cx);
        let (Type::Array(e) | Type::ArrBox(e)) = &core else {
            return Ok(None);
        };
        if !self.open(e, cx) {
            return Ok(None);
        }
        let list = self.ty(&core, cx, at, Pos::Inner)?;
        Ok(Some(match undefined || null {
            true => quote! { Option<#list> },
            false => list,
        }))
    }

    /// The names the parameters `v` hoists are numbered past: the type
    /// parameters its binding declares, which for a method are all of
    /// its type's.
    pub(crate) fn fresh(&self, scope: &[&TypeParam], v: &Variant<'_>, method: bool) -> Fresh {
        let given: Vec<_> = v.args.iter().filter_map(|a| a.arm.given.taken()).collect();
        let mut taken = LocalScope::default();
        for p in scope {
            let result = mentions(&v.member.result, std::slice::from_ref(*p));
            if method || result || given.iter().any(|t| names(t, &p.name)) {
                taken.claim(rustify(Kind::Type, &p.name));
            }
        }
        let params = Vec::new();
        Fresh { taken, params }
    }

    /// A parameter of type `t` with each argument of `t` that lowers to
    /// `JsValue` hoisted to a type parameter of the binding, where `t` is
    /// a generic class of the IR that isn't built through a factory
    /// (CONVENTIONS.md, "Generic hoisting for parameters").
    pub(crate) fn hoisted(
        &self,
        t: &Type,
        cx: &Context<'_>,
        at: &At<'_>,
        fresh: &mut Fresh,
    ) -> Result<Option<TokenStream>, Unbound> {
        let Type::Named(r) = t else {
            return Ok(None);
        };
        let Some((loc, decl @ TypeDecl::Class(c))) = self.symbols.resolve_decl(&r.path, cx) else {
            return Ok(None);
        };
        let lib = self.symbols.lib_of(&r.path, cx);
        // What another crate declares takes the arguments written.
        let mapped = |m: &String| self.externalised.contains(m);
        let foreign = lib.is_some() || self.stands_for_external(c, &loc);
        let foreign = foreign || loc.module.as_ref().is_some_and(mapped) || self.is_record(&loc, c);
        if foreign || c.tparams.is_empty() || is_dictionary(&self.symbols, t, cx) {
            return Ok(None);
        }
        let before = fresh.params.len();
        let args = self.type_args(r, &c.tparams, cx, at, Pos::Param, Some(fresh))?;
        if fresh.params.len() == before {
            return Ok(None);
        }
        let path = self.type_path(&loc, decl, lib, cx, at)?;
        Ok(Some(quote! { &#path #args }))
    }

    /// The arguments `r` gives a type declared with `tparams`: as
    /// written, a trailing run of them left to the declared defaults.
    /// With `fresh`, each that lowers to `JsValue`, written or left out,
    /// is a type parameter of the binding instead, which the defaults
    /// after it then read.
    pub(crate) fn type_args(
        &self,
        r: &TypeRef,
        tparams: &[TypeParam],
        cx: &Context<'_>,
        at: &At<'_>,
        pos: Pos,
        mut fresh: Option<&mut Fresh>,
    ) -> Result<TokenStream, Unbound> {
        if r.args.len() > tparams.len() {
            return Err("type arguments its declaration has no parameters for".into());
        }
        let count = match fresh {
            Some(_) => tparams.len(),
            None => r.args.len(),
        };
        // A default naming an earlier parameter reads with its argument.
        let written = |a: &Type| self.symbols.absolute(a, cx, &Default::default());
        let earlier = tparams.iter().map(|p| p.name.as_str());
        let mut read: HashMap<&str, Type> = earlier.zip(r.args.iter().map(written)).collect();
        let inside = self.symbols.inside(&r.path, cx);
        let within = |d: &Type, read: &HashMap<&str, Type>| {
            let dcx = inside.as_ref()?;
            Some(self.symbols.absolute(d, &dcx.with_tparams(tparams), read))
        };
        let stated =
            |i: usize, read: &HashMap<&str, Type>| within(tparams[i].default.as_ref()?, read);
        let default = |i: usize, read: &HashMap<&str, Type>| {
            let d = tparams[i].default.as_ref().map(crate::types::unboxed);
            d.and_then(|d| within(&d, read)).unwrap_or(Type::Any)
        };
        let closed = |i: usize| matches!(&tparams[i].default, Some(d) if !mentions(d, tparams));
        // Arguments the IR writes as the declared defaults, each of them,
        // are left to them wherever the type is written, whatever they
        // read as there.
        // The default as it is written or as it reads, its boxes as their
        // values: a box the default lacks is another type.
        let at_default = |i: usize, a: &Type, read: &HashMap<&str, Type>| {
            let a = written(a);
            closed(i) && (a == default(i, read) || Some(a) == stated(i, read))
        };
        let defaults = |(i, a): (usize, &Type)| at_default(i, a, &read);
        let whole = r.args.len() == tparams.len() || r.args.is_empty();
        if fresh.is_none() && whole && r.args.iter().enumerate().all(defaults) {
            return Ok(quote! {});
        }
        let mut hoisted: Vec<TypeParam> = Vec::new();
        // The arguments up to the last one hoisted are all written.
        let mut floor = 0;
        let mut args = Vec::new();
        for (i, p) in tparams.iter().enumerate().take(count) {
            let (arg, erased) = match r.args.get(i) {
                Some(a) => {
                    let arg = self.ty(a, cx, at, pos)?;
                    let erased = self.erased_enum(a, &arg, cx);
                    (arg, erased)
                }
                None => {
                    let d = default(i, &read);
                    let cx = &cx.with_tparams(&hoisted);
                    let arg = self.ty(&d, cx, at, pos)?;
                    let erased = self.erased_enum(&d, &arg, cx);
                    read.insert(&p.name, d);
                    (arg, erased)
                }
            };
            args.push(match &mut fresh {
                Some(fresh) if is_js_value(&arg) || erased => {
                    // A declared type of the name would be shadowed.
                    let declares = |name: &str| {
                        let found = self.symbols.resolve(&Path::new([name]), cx);
                        matches!(found, Some(Target::Decl(..)))
                    };
                    let base = rustify(Kind::Type, &p.name);
                    let mut name = fresh.taken.declare(&base, Suffix::Pascal);
                    while declares(&name) {
                        name = fresh.taken.declare(&base, Suffix::Pascal);
                    }
                    read.insert(&p.name, Type::named([&name]));
                    floor = i + 1;
                    let id = cased(Kind::Type, &name);
                    let (bound, default) = (None, None);
                    hoisted.push(TypeParam {
                        name,
                        bound,
                        default,
                    });
                    quote! { #id }
                }
                _ => arg,
            });
        }
        let cx = &cx.with_tparams(&hoisted);
        while args.len() > floor {
            let i = args.len() - 1;
            // A default naming no parameter reads as its declaration
            // states it, with Rust's string.
            let declared = match pos {
                Pos::ParamJs if closed(i) => Pos::Param,
                pos => pos,
            };
            // No argument is a default that has no type here.
            let default = default(i, &read);
            let Ok(read) = self.ty(&default, cx, at, declared) else {
                break;
            };
            // The declaration states an enum as the string it is.
            let stated = closed(i).then(|| self.default_arg(&default, false, cx, at).ok());
            let last = args[i].to_string();
            let same = |default: &TokenStream| {
                let default = default.to_string();
                default == last || (default == "Undefined" && last == "()")
            };
            match same(&read) || stated.flatten().as_ref().is_some_and(same) {
                true => args.pop(),
                false => break,
            };
        }
        if let Some(fresh) = fresh {
            fresh.params.extend(hoisted.iter().cloned());
        }
        match args.is_empty() {
            true => Ok(quote! {}),
            false => Ok(quote! { <#(#args),*> }),
        }
    }

    /// The readings of `v`, a member of `class`, where an argument of it
    /// infers not every type parameter: the plain one, and the `_typed`
    /// twin where its result differs. A constructor's parameters are its
    /// type's, and its result the type over them.
    pub(crate) fn readings(
        &self,
        v: &Variant<'_>,
        class: Option<&Class>,
        cx: &Context<'_>,
        at: &At<'_>,
    ) -> Option<(Reading, Option<Reading>)> {
        let m = v.member;
        let (own, result) = match (&m.kind, class) {
            (MemberKind::New(_), Some(c)) => {
                let args = c.tparams.iter().map(|p| Type::named([&p.name])).collect();
                let path = Path::new([&c.name]);
                (&c.tparams, Type::Named(TypeRef { path, args }))
            }
            (MemberKind::Method(_), _) => (&m.tparams, m.result.clone()),
            _ => return None,
        };
        let constructs = matches!(m.kind, MemberKind::New(_));
        let given: Vec<_> = v.args.iter().filter_map(|a| a.arm.given.taken()).collect();
        let inferred = |p: &TypeParam| given.iter().any(|t| names(t, &p.name));
        // A key is given as its string: alone, it leaves nothing open.
        let key = |p: &TypeParam| matches!(p.bound, Some(Bound::KeyOf(_)));
        if own.iter().all(|p| inferred(p) || key(p)) {
            return None;
        }
        let cx = &inside(cx, m);
        // The parameters a reading keeps, and what it gives the others.
        let read = |typed: bool, name: String| {
            let mut defaults: HashMap<&str, Type> = HashMap::new();
            let mut kept = Vec::new();
            for p in own {
                let named = typed && (constructs || mentions(&result, std::slice::from_ref(p)));
                if inferred(p) || named {
                    kept.push(p.clone());
                    continue;
                }
                let default = match constructs {
                    // A type's default reads an earlier parameter as given.
                    true => {
                        let default = p.default.as_ref().map(crate::types::unboxed);
                        default.map(|d| substituted(&d, &defaults))
                    }
                    false => self.open_default(p, own, &result, cx),
                };
                defaults.insert(&p.name, default.unwrap_or(Type::Any));
            }
            let reads = |t: &Type| substituted(t, &defaults);
            let mut member = m.clone();
            member.result = reads(&result);
            if !constructs {
                member.tparams = kept;
            }
            let mut args = v.args.clone();
            args.iter_mut().for_each(|a| a.arm.ty = reads(&a.arm.ty));
            let whole = v.whole;
            Reading {
                member,
                name,
                args,
                whole,
            }
        };
        let plain = read(false, v.name.clone());
        let typed = read(true, format!("{}_typed", v.name));
        // The two are only compared here: a binding states its own.
        let lowered = |r: &Reading| {
            let cx = cx.with_tparams(&r.member.tparams);
            let lowered = self.asked(|| self.ty(&r.member.result, &cx, at, Pos::Ret));
            lowered.map(|t| t.to_string()).ok()
        };
        let differs = lowered(&typed) != lowered(&plain);
        Some((plain, differs.then_some(typed)))
    }

    /// What a method reads its parameter `p` as where nothing infers it:
    /// the default of the type it is an argument of in `result`, else its
    /// own, else the class it is bounded by.
    fn open_default(
        &self,
        p: &TypeParam,
        own: &[TypeParam],
        result: &Type,
        cx: &Context<'_>,
    ) -> Option<Type> {
        let bound = || match &p.bound {
            Some(Bound::Subtype(c @ Type::Named(r))) if !mentions(c, own) => {
                let class = matches!(
                    self.symbols.resolve_decl(&r.path, cx),
                    Some((_, TypeDecl::Class(_)))
                );
                class.then(|| c.clone())
            }
            _ => None,
        };
        let owning = self.owning_default(result, p, cx);
        // The reading's string is the primitive, which no type declares
        // as a default: it is read in each position, never left out.
        match owning.or_else(|| p.default.clone()).or_else(bound) {
            Some(Type::StrBox) => Some(Type::Str),
            default => default,
        }
    }

    /// The default declared by the first type in `t` that takes `p` as an
    /// argument. One naming that type's own parameters stands for nothing
    /// here.
    fn owning_default(&self, t: &Type, p: &TypeParam, cx: &Context<'_>) -> Option<Type> {
        let within = |ts: &[Type]| ts.iter().find_map(|t| self.owning_default(t, p, cx));
        let of = std::slice::from_ref(p);
        match t {
            Type::Named(r) => {
                let taken = |a: &Type| matches!(a, Type::Named(a) if param_of(a, of).is_some());
                let Some(i) = r.args.iter().position(taken) else {
                    return within(&r.args);
                };
                let (_, TypeDecl::Class(c)) = self.symbols.resolve_decl(&r.path, cx)? else {
                    return None;
                };
                let default = c.tparams.get(i)?.default.as_ref()?;
                let inside = self.symbols.inside(&r.path, cx)?;
                let closed = !mentions(default, &c.tparams);
                closed.then(|| self.symbols.absolute(default, &inside, &HashMap::new()))
            }
            Type::Array(t) | Type::ArrBox(t) | Type::Nullable(t, _) | Type::Future(t, _) => {
                self.owning_default(t, p, cx)
            }
            Type::Union(ts) | Type::Tuple(ts) | Type::TupleBox(ts) => within(ts),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::{rust, GenerateOptions};

    fn mono() -> GenerateOptions {
        GenerateOptions::new().experimental_generic_mono(true)
    }

    /// `ir` as Rust on one line, its `wasm_bindgen` paths bare.
    fn bound(ir: &str, options: &GenerateOptions) -> String {
        let out = rust(ir, options);
        let out = out.split_whitespace().collect::<Vec<_>>().join(" ");
        let out = out.replace("::wasm_bindgen::convert::", "");
        let out = out.replace("::wasm_bindgen::", "").replace("( ", "(");
        out.replace(", )", ")")
            .replace("< ", "<")
            .replace(", >", ">")
    }

    fn has(out: &str, items: &[&str]) {
        for item in items {
            assert!(out.contains(item), "no `{item}` in:\n{out}");
        }
    }

    #[test]
    fn a_type_parameter_is_cased_as_a_type_is() {
        let ir = "ir 1;
                  class Flow<PARAMS, _T = Any> { new(); get(key: _T): PARAMS; each<itemType>(x: itemType): PARAMS; }";
        for options in [GenerateOptions::new(), mono()] {
            let out = bound(ir, &options);
            has(&out, &["pub type Flow<Params", "T", "ItemType"]);
            for raw in ["PARAMS", "_T", "itemType"] {
                assert!(!out.contains(raw), "`{raw}` in:\n{out}");
            }
        }
    }

    /// Parameters in scope together that case alike are numbered, the
    /// first declared keeping the name, and one the generator names is
    /// named past them.
    #[test]
    fn type_parameters_that_case_alike_are_numbered() {
        let ir = "ir 1;
                  class Pair<T, _T, t = Any> { new(); first(): T; second(): _T; third(): t; each<K, k>(a: K, b: k): _T; }
                  class View<_T> { set bytes(x: ArrayBufferView); get held(): _T; }
                  type Both<V, v> = (V, v);
                  pick<A, a>(x: A, y: a): a;
                  both(): Both<f64, str>;";
        for options in [GenerateOptions::new(), mono()] {
            let out = bound(ir, &options);
            has(
                &out,
                &["pub type Pair<T", "pub type Both<V, V2>", "pub fn pick<A"],
            );
            for alike in [
                "T, T>",
                "T, T,",
                "T: JsGeneric, T:",
                "K, K>",
                "K: JsGeneric, K:",
            ] {
                assert!(!out.contains(alike), "`{alike}` in:\n{out}");
            }
        }
        let out = bound(ir, &mono());
        has(
            &out,
            &[
                "pub type Pair<T = JsValue, T2 = JsValue, T3 = JsValue>;",
                "pub fn second<T, T2, T3>(this: &Pair<T, T2, T3>) -> T2",
                "pub fn each<T, T2, T3, K, K2>(this: &Pair<T, T2, T3>, a: K, b: K2) -> T2",
                "pub fn pick<A, A2>(x: A, y: A2) -> A2",
                "pub fn set_bytes<T, U: ::js_sys::TypedArray>(this: &View<T>, val: &U)",
            ],
        );
    }

    #[test]
    fn a_parameter_cased_as_a_name_the_output_spells_bare_is_numbered() {
        let ir = "ir 1;
                  class Bag<array> { get(): arr<array>; one(): array; each<promise>(x: promise): array; }
                  class Held<Self> { get(): Self; }
                  class Tried<result> { get(): result throws; }
                  pick<promise>(x: promise): future<promise>;
                  take(b: Bag<Any>);
                  keep<T, Item>(x: T, y: Item): Item;";
        let out = bound(ir, &GenerateOptions::new());
        has(
            &out,
            &[
                "pub type Bag<Array2: JsGeneric = JsValue>;",
                "pub fn get<Array2: JsGeneric>(this: &Bag<Array2>) -> Vec<Array2>;",
                "pub fn one<Array2: JsGeneric>(this: &Bag<Array2>) -> Array2;",
                "pub fn each<Array2: JsGeneric, Promise2: JsGeneric>(this: &Bag<Array2>, x: &Promise2) -> Array2;",
                "pub type Held<Self2: JsGeneric = JsValue>;",
                "pub fn get<Self2: JsGeneric>(this: &Held<Self2>) -> Self2;",
                "pub fn get<Result2: JsGeneric>(this: &Tried<Result2>) -> Result<Result2, JsValue>;",
                "pub fn pick_promise<Promise2: JsGeneric>(x: &Promise2) -> Promise<Promise2>;",
                "pub fn take<Array2: JsGeneric>(b: &Bag<Array2>);",
                "pub fn keep<T: JsGeneric, Item: JsGeneric>(x: &T, y: &Item) -> Item;",
            ],
        );
        let out = bound(ir, &mono());
        has(
            &out,
            &[
                "pub type Bag<Array2 = JsValue>;",
                "pub fn get<Array2>(this: &Bag<Array2>) -> Vec<Array2> where Vec<Array2>: FromWasmAbi;",
                "pub fn each<Array2, Promise2>(this: &Bag<Array2>, x: Promise2) -> Array2 where Promise2: IntoWasmAbi, Array2: FromWasmAbi;",
                "pub fn get<Self2>(this: &Held<Self2>) -> Self2 where Self2: FromWasmAbi;",
                "pub fn get<Result2>(this: &Tried<Result2>) -> Result<Result2, JsValue> where Result2: FromWasmAbi;",
                "pub fn pick_promise<Promise2>(x: Promise2) -> Promise<Promise2> where Promise2: IntoWasmAbi;",
                "pub fn take<Array2>(b: &Bag<Array2>);",
                "pub fn keep<T, Item>(x: T, y: Item) -> Item where T: IntoWasmAbi, Item: IntoWasmAbi + FromWasmAbi;",
            ],
        );
    }

    #[test]
    fn a_parameter_named_as_its_type_is_named_apart() {
        let ir = "ir 1;
                  class Stack<Stack> { new(); push(x: Stack): Stack; peek(): .Stack<Stack>; }
                  class Queue { each<Queue>(x: Queue): .Queue; }";
        for options in [GenerateOptions::new(), mono()] {
            let out = bound(ir, &options);
            assert!(!out.contains("Stack<Stack>"), "{out}");
            assert!(out.contains("(this: &Stack<T>, x: "), "{out}");
            assert!(out.contains("(this: &Queue, x: "), "{out}");
            assert!(out.contains("pub fn each<T"), "{out}");
        }
    }

    #[test]
    fn a_parameter_is_named_apart_from_the_types_its_class_names() {
        let ir = "ir 1;
                  class T {}
                  class Stack<Stack> extends T { peek(): T; push(x: Stack); }";
        for options in [GenerateOptions::new(), mono()] {
            let out = bound(ir, &options);
            assert!(out.contains("(this: &Stack<U>) -> T"), "{out}");
            assert!(out.contains("(this: &Stack<U>, x: "), "{out}");
        }
    }

    fn before(out: &str, first: &str, then: &str) {
        has(out, &[first, then]);
        assert!(out.find(first) < out.find(then), "{out}");
    }

    #[test]
    fn an_argument_written_as_a_default_with_a_box_is_left_to_it() {
        let ir = "ir 1;\nclass D<T> {}\nclass C<T = D<Unit>> { get m(): C<D<Unit>>; }\n\
                  class F<T = D<Vec<f16>>> { get m(): F<D<Vec<f16>>>; get n(): F<D<Vec<i8>>>; }";
        let out = bound(ir, &GenerateOptions::new());
        has(
            &out,
            &[
                "pub fn m<T: JsGeneric>(this: &C<T>) -> C;",
                "pub fn m<T: JsGeneric>(this: &F<T>) -> F;",
            ],
        );
        assert!(!out.contains("pub fn n"), "{out}");
    }

    #[test]
    fn an_argument_with_a_box_its_default_lacks_is_not_the_default() {
        let ir = "ir 1;\nclass D<T> {}\n\
                  class A<T = unit> { get m(): A<Unit>; get n(): A<unit>; }\n\
                  class E<T = D<f64[]>> { get m(): E<D<Vec<f64>>>; get n(): E<D<f64[]>>; }\n\
                  class B<T = Unit> { get m(): B<Unit>; get n(): B<unit>; }";
        let out = bound(ir, &GenerateOptions::new());
        has(
            &out,
            &[
                "pub fn n<T: JsGeneric>(this: &A<T>) -> A;",
                "pub fn n<T: JsGeneric>(this: &E<T>) -> E;",
                "pub fn m<T: JsGeneric>(this: &B<T>) -> B;",
                "pub fn n<T: JsGeneric>(this: &B<T>) -> B;",
            ],
        );
        // `A<Unit>` and `E<D<Vec<f64>>>` have no binding.
        assert_eq!(out.matches("pub fn m").count(), 1, "{out}");
    }

    const ENVELOPE: &str = "ir 1;\nclass Envelope<Meta = Any, Body = Any> { forward(other: Envelope<Any, Any>): str; copy(): Envelope<Any, Any>; static check(e: Envelope<Any, Any>): str; label(e: Envelope<Str, Any>): str; maybe(e: Envelope<Any, Any>?, tag: str): str; set held(value: Envelope<Any, Any>); }\n";

    #[test]
    fn a_parameter_hoists_the_arguments_that_lower_to_js_value() {
        let ir = format!("{ENVELOPE}relay<Meta>(e: Envelope<Any, Any>, meta: Meta): str;");
        let erased = [
            // Past the type's parameters for a method, which reads them.
            "pub fn forward<Meta: JsGeneric, Body: JsGeneric, Meta2: JsGeneric, Body2: JsGeneric>(this: &Envelope<Meta, Body>, other: &Envelope<Meta2, Body2>) -> String;",
            "pub fn check<Meta: JsGeneric, Body: JsGeneric>(e: &Envelope<Meta, Body>) -> String;",
            // After the binding's own, and only where nothing else is held.
            "pub fn relay<Meta: JsGeneric, Meta2: JsGeneric, Body: JsGeneric>(e: &Envelope<Meta2, Body>, meta: &Meta) -> String;",
            "e: &Envelope<JsString, Body2>) -> String;",
            // A result, a setter's value and an `Option` keep the defaults.
            "(this: &Envelope<Meta, Body>) -> Envelope;",
            "e: Option<&Envelope>, tag: &str) -> String;",
            "val: &Envelope);",
        ];
        has(&bound(&ir, &GenerateOptions::new()), &erased);
        let unbounded = ["pub fn check<Meta, Body>(e: &Envelope<Meta, Body>) -> String;"];
        has(&bound(&ir, &mono()), &unbounded);
    }

    #[test]
    fn a_hoisted_parameter_is_read_by_later_defaults_and_shadows_no_type() {
        let ir = "ir 1;\nclass Body {}\nclass Props<T = Any> {}\nclass Req<M = Any, Cf = Props<M>> {}\nclass Queue<Body = Any> {}\ninterface Options<T = Any> { @js(object) new(); }\nclass Request<R = Any> { get r(): R; }\nsend(r: Req, q: Queue<Any>, d: Options<Any>, p: Request<Any>);";
        // A dictionary is made by its factory, which nothing else types.
        // A class the IR declares hoists, a platform crate's namesake or not.
        let sent = ["(r: &Req<M>, q: &Queue<Body2>, d: &Options, p: &Request<R>);"];
        has(&bound(ir, &GenerateOptions::new()), &sent);
    }

    #[test]
    fn a_parameter_hoists_an_enum_of_shapes_as_it_does_js_value() {
        // `CfProperties` is the incoming or the outgoing shape, so Rust
        // declares it as `Object`: a request of either is taken.
        let ir = "ir 1;\ninterface In { get a(): f64; }\ninterface Out { get b(): f64; }\nenum Cf { In(In); Out(Out); }\nclass Req<M = Any, C = Cf> {}\nsend(r: Req);\nwritten(r: Req<Any, Cf>);\nmade(): Req;";
        let sent = [
            "pub fn send<M: JsGeneric, C: JsGeneric>(r: &Req<M, C>);",
            "pub fn written<M: JsGeneric, C: JsGeneric>(r: &Req<M, C>);",
            // A result keeps the declared defaults.
            "pub fn made() -> Req;",
        ];
        has(&bound(ir, &GenerateOptions::new()), &sent);
    }

    #[test]
    fn mono_bounds_a_parameter_by_how_it_crosses() {
        let ir = "ir 1;\nclass Row<T = Any> {}\ninterface S<T> { put(v: T); all(vs: arr<T>); rows(rs: arr<Row<T>>); get(): T; find(): T?; both(): T?!; list(): arr<T>; row(): Row<T>; load(): future<T>; maybe(): future<T?>; held(): future<Row<T>>; swap(v: T): future<T>; listed(): future<arr<T>>; }";
        let crossing = [
            "pub fn put<T>(this: &S<T>, v: T) where T: IntoWasmAbi;",
            "vs: &[T]) where T: RefIntoWasmAbi;",
            "rs: &[Row<T>]) where Row<T>: RefIntoWasmAbi;",
            "-> T where T: FromWasmAbi;",
            "-> Option<T> where Option<T>: FromWasmAbi;",
            "-> Nullable<Option<T>> where T: NullableFromWasmAbi;",
            "-> Vec<T> where Vec<T>: FromWasmAbi;",
            // A handle crosses the same over any arguments.
            "pub fn row<T>(this: &S<T>) -> Row<T>;",
            "-> Result<T, JsValue> where T: FromWasmAbi + 'static;",
            "-> Result<Option<T>, JsValue> where Option<T>: FromWasmAbi, T: 'static;",
            "-> Result<Row<T>, JsValue> where T: 'static;",
            "-> Result<T, JsValue> where T: IntoWasmAbi + FromWasmAbi + 'static;",
            // An awaited list of them stays the handle.
            "-> Result<Array<T>, JsValue> where T: 'static;",
        ];
        has(&bound(ir, &mono()), &crossing);
        // Erased, only what an `async fn` awaits is converted.
        let awaited = [
            "pub async fn load<T: JsGeneric + FromWasmAbi>(this: &S<T>)",
            "-> Result<Option<T>, JsValue> where Option<T>: FromWasmAbi;",
            "pub fn get<T: JsGeneric>(this: &S<T>) -> T;",
            "-> Result<Array<T>, JsValue>;",
        ];
        has(&bound(ir, &GenerateOptions::new()), &awaited);
    }

    #[test]
    fn mono_bounds_a_parameter_an_alias_names_as_one_named_in_place() {
        let ir = "ir 1;\nclass Row<T = Any> {}\ntype List<T> = arr<T>;\ntype Same<T> = T;\ninterface S<T> { put(v: Same<T>); all(vs: List<T>); rows(rs: List<Row<T>>); get(): Same<T>; list(): List<T>; load(): future<Same<T>>; listed(): future<List<T>>; }";
        let crossing = [
            "pub fn put<T>(this: &S<T>, v: T) where T: IntoWasmAbi;",
            "vs: &[T]) where T: RefIntoWasmAbi;",
            "rs: &[Row<T>]) where Row<T>: RefIntoWasmAbi;",
            "-> T where T: FromWasmAbi;",
            "-> Vec<T> where Vec<T>: FromWasmAbi;",
            "-> Result<T, JsValue> where T: FromWasmAbi + 'static;",
            "-> Result<Array<T>, JsValue> where T: 'static;",
        ];
        has(&bound(ir, &mono()), &crossing);
    }

    #[test]
    fn an_optional_argument_naming_a_type_parameter_takes_no_option() {
        let ir = "ir 1;\nclass Row<T = Any> {}\ninterface S<T> { a(vs: arr<T>?, tag: str); b(r: Row<T>?, tag: str); c(r: Row<Str>?, tag: str); }";
        // `None` would leave the parameter to infer.
        let taken = [
            "vs: &[T], tag: &str);",
            "r: &Row<T>, tag: &str);",
            "r: Option<&Row<JsString>>, tag: &str);",
        ];
        has(&bound(ir, &GenerateOptions::new()), &taken);
    }

    #[test]
    fn an_optional_untyped_function_takes_its_option() {
        let ir = "ir 1;\ninterface S { a<M>(f: fn(...Arr<M>)?, tag: str); b<M>(fs: arr<fn(...Arr<M>)>?, tag: str); }";
        // A function with a rest parameter is `Function`, which names
        // no parameter for `None` to leave.
        let taken = [
            "pub fn a(this: &S, f: Option<&Function>, tag: &str);",
            "pub fn b(this: &S, fs: Option<&[Function]>, tag: &str);",
        ];
        has(&bound(ir, &GenerateOptions::new()), &taken);
    }

    #[test]
    fn a_members_own_parameters_stand_as_its_signature_names_them() {
        let ir = "ir 1;\ninterface A<X> { run<Options, Input>(i: Input, o: Options): X; }\nclass Boxed<T = Any> { static from<T>(value: T!): Boxed<T>; }";
        let declared = [
            "pub fn run<X, Input, Options>(this: &A<X>, i: Input, o: Options) -> X",
            // The `impl` over the type's parameters declares one named as it.
            "impl<T> Boxed<T> { pub fn from_with_null_typed() -> Boxed<T>",
        ];
        has(&bound(ir, &mono()), &declared);
    }

    #[test]
    fn an_argument_written_as_the_declared_default_is_left_to_it() {
        let ir = "ir 1;\nclass Named<T = Str> {}\nclass Pair<A = Str, B = A> {}\ninterface Fetcher<T = unit> {}\ninterface Maybe<T = Named<Str>!> {}\nnamed(): Named<Str>;\npair(): Pair<Str, Str>;\nmixed(): Pair<Str, F64>;\nfetcher(f: Fetcher<unit>, m: Maybe<Named<Str>!>);";
        let out = bound(ir, &mono());
        let left = [
            "pub type Named<T = String>;",
            "pub fn named() -> Named;",
            // One that only reads as the default does is another type
            // where its strings are handles.
            "pub fn pair() -> Pair;",
            "pub fn pair_js_string() -> Pair<JsString>;",
            "pub fn mixed() -> Pair<String, f64>;",
            // Nothing, or an empty, is declared as the handle holding it.
            "pub type Fetcher<T = Undefined>;",
            "pub type Maybe<T = JsNullable<Named>>;",
            "pub fn fetcher(f: &Fetcher, m: &Maybe);",
        ];
        has(&out, &left);
        assert!(!out.contains("named_js_string"), "{out}");
    }

    #[test]
    fn an_enum_declared_as_a_default_is_the_string_it_is_in_either_mode() {
        let ir = "ir 1;\nenum Kind { @js(\"a\") A; @js(\"b\") B; }\nclass Held<T in (Kind) = Kind> { get value(): T; }\nmake(): Held<Kind>;";
        for options in [GenerateOptions::new(), mono()] {
            let out = bound(ir, &options);
            assert!(out.contains("= JsString>;"), "{out}");
            assert!(out.contains("-> Held;"), "{out}");
        }
    }

    #[test]
    fn an_argument_spelled_as_the_default_is_declared_is_left_to_it() {
        let ir = "ir 1;\nenum Kind { @js(\"a\") A; @js(\"b\") B; }\nclass Held<T = Kind> { get value(): T; }\nmake(): Held<Str>;";
        let out = bound(ir, &mono());
        // The enum is declared as the string handle the variant returns.
        has(
            &out,
            &[
                "pub fn make() -> Held<String>;",
                "pub fn make_js_string() -> Held;",
            ],
        );
    }

    #[test]
    fn an_enum_of_literals_as_a_default_is_a_string_and_the_enum_only_of_an_alias_under_mono() {
        let ir =
            "ir 1;\nenum Kind { @js(\"a\") A; @js(\"b\") B; }\ninterface Of<E> { get e(): E; }\n\
                  class Named<T = Kind> {}\ntype N<E = Kind> = fn(Of<E>);\nnamed(): Named<Kind>;";
        let out = bound(ir, &mono());
        let native = [
            "pub type Named<T = JsString>;",
            "pub type N<E = Kind> =",
            "pub fn named() -> Named;",
        ];
        has(&out, &native);
        let out = bound(ir, &GenerateOptions::new());
        let handles = [
            "pub type Named<T: JsGeneric = JsString>;",
            "pub type N<E = JsString> =",
        ];
        has(&out, &handles);
    }

    #[test]
    fn an_enum_of_payloads_in_an_argument_or_a_default_is_any_value() {
        let ir = "ir 1;\ninterface S1 { get a(): f64; }\ninterface S2 { get b(): f64; }\nenum Sh { S1(S1); N(f64); }\n\
                  class Hd<T> {}\nclass D<T = Sh?> {}\nclass E<T = Arr<Sh>> {}\n\
                  f(): Hd<Sh?>;\ng(): Hd<arr<Sh!>>;\nh(x: Hd<Sh?>);\ni(x: arr<Sh>);";
        let out = bound(ir, &GenerateOptions::new());
        let erased = [
            "pub type D<T: JsGeneric = JsValue>;",
            "pub type E<T: JsGeneric = Array>;",
            "pub fn f() -> Hd;",
            "pub fn g() -> Hd<Array>;",
            "pub fn h<T: JsGeneric>(x: &Hd<T>);",
            // A list outside one holds the enum.
            "pub fn i(x: &[Sh]);",
        ];
        has(&out, &erased);
        let out = bound(ir, &mono());
        let erased = [
            "pub type D<T = JsValue>;",
            "pub type E<T = Array>;",
            "pub fn f() -> Hd;",
            "pub fn g() -> Hd<Array>;",
        ];
        has(&out, &erased);
    }

    const STORE: &str = "ir 1;\ninterface Row<T = Date> { get value(): T; }\ninterface Cursor<T = Str> { next(): T; }\nclass Date {}\n";

    #[test]
    fn a_parameter_no_argument_infers_reads_at_its_default_beside_a_typed_twin() {
        let ir = format!("{STORE}interface Store {{ put<T>(key: str, value: T); run<T = F64>(): Row<T>; list<T = F64>(): arr<T>; pick<T: Cursor<Str>>(): T; any<T>(): T; }}");
        let read = [
            "pub fn put<T: JsGeneric>(this: &Store, key: &str, value: &T);",
            // The type the parameter is an argument of gives the default.
            "pub fn run(this: &Store) -> Row;",
            "pub fn run_typed<T: JsGeneric>(this: &Store) -> Row<T>;",
            "pub fn list(this: &Store) -> Vec<f64>;",
            "pub fn pick(this: &Store) -> Cursor;",
            "pub fn pick_typed<T: JsGeneric>(this: &Store) -> T;",
            "pub fn any(this: &Store) -> JsValue;",
        ];
        has(&bound(&ir, &GenerateOptions::new()), &read);
    }

    #[test]
    fn typed_closes_the_name_before_the_forms_derived_from_it() {
        let ir = format!("{STORE}interface Store {{ scan<T>(): Cursor<T> throws; load<T>(): future<Row<T>>; get<T>(key: str): T; get<T>(key: str, n: f64): T; peek<T>(): T; static peek<T>(): T; }}");
        let out = bound(&ir, &GenerateOptions::new());
        let named = [
            "pub fn scan_typed<T: JsGeneric>(this: &Store) -> Result<Cursor<T>, JsValue>;",
            "pub fn load_typed_promise<T: JsGeneric>(",
            "pub fn get_with_n_typed<T: JsGeneric>(",
            "pub fn peek_static_typed<T: JsGeneric>(",
        ];
        has(&out, &named);
        // Every plain binding stands before the first twin.
        before(&out, "fn get_with_n(", "fn get_typed<");
        let read = [
            "pub fn scan(this: &Store) -> Result<Cursor, JsValue>;",
            // The default a reading gives is read in each position.
            "pub fn scan_js_string(this: &Store) -> Result<Cursor<JsString>, JsValue>;",
            "pub fn scan_typed<T>(this: &Store) -> Result<Cursor<T>, JsValue>;",
        ];
        has(&bound(&ir, &mono()), &read);
    }

    #[test]
    fn a_reading_compared_warns_of_nothing_no_binding_states() {
        let ir = "ir 1;\ninterface S { a<M>(): future<buffer, never>; }";
        let only = GenerateOptions::new().promise_returns(crate::PromiseReturns::Async);
        assert_eq!(crate::warnings(ir, &only), "");
        let erased =
            "union `ArrayBuffer | ArrayBufferView` has no common supertype, erased to JsValue";
        assert_eq!(crate::warnings(ir, &GenerateOptions::new()), erased);
    }

    #[test]
    fn a_parameter_the_result_never_names_is_dropped_from_both() {
        let ir = "ir 1;\ninterface S { each<T>(f: fn(T, ...arr<Any>)): f64; of<T>(...items: arr<T>): arr<T>; }";
        let out = bound(ir, &GenerateOptions::new());
        // A rest is `&[JsValue]`, which names nothing, but for mono.
        let read = [
            "pub fn each(this: &S, f: &Function) -> f64;",
            "pub fn of_typed<T: JsGeneric>(this: &S, items: &[JsValue]) -> Vec<T>;",
        ];
        has(&out, &read);
        assert!(!out.contains("each_typed"), "{out}");
        let out = bound(ir, &mono());
        assert!(!out.contains("of_typed"), "{out}");
    }

    #[test]
    fn a_constructor_reads_the_parameters_it_leaves_open_at_their_defaults() {
        let ir = "ir 1;\nclass Chained<A = Str, B = A, C = F64> { new(c: C); }\nclass Stream<I = Any, O = Any> { new(); new(t: I, u: O); }";
        let out = bound(ir, &GenerateOptions::new());
        let made = [
            "pub fn new<C: JsGeneric>(c: &C) -> Chained<JsString, JsString, C>;",
            ") -> Chained<A, B, C>;",
            "pub fn new() -> Stream;",
        ];
        has(&out, &made);
        // A constructor's twin follows it.
        before(&out, "fn new_typed<I", "fn new_with_t_and_u<I");
        assert!(!out.contains("new_with_t_and_u_typed"), "{out}");
    }

    #[test]
    fn each_variant_infers_from_the_arguments_it_takes() {
        let read = [
            "pub fn generic<T: JsGeneric>(x: &T) -> Option<T>;",
            "pub fn generic_with_null() -> JsValue {",
            "pub fn generic_with_null_typed<T: JsGeneric>() -> Option<T> {",
        ];
        let ir = "ir 1;\ngeneric<T>(x: T!): T!;";
        has(&bound(ir, &GenerateOptions::new()), &read);
    }

    #[test]
    fn a_box_in_a_default_is_its_values_class_and_a_default_with_no_type_any_value() {
        let out = rust(
            "ir 1;\ninterface H<T = Unit> {}\nclass A<T = H<Vec<u64>>, U = Vec<u8>> {}\nclass B<T = f16[]> {}\nclass D<T = Vec<u8>, U = f64> { new(); }\na(): A<f64, str>;\nb(): B;\nd(): D<u8[], f64>;",
            &GenerateOptions::new(),
        );
        for item in [
            "pub type H<T: ::wasm_bindgen::JsGeneric = Undefined>;",
            "T: ::wasm_bindgen::JsGeneric = H<BigUint64Array>,",
            "U: ::wasm_bindgen::JsGeneric = Uint8Array,",
            "pub type B<T: ::wasm_bindgen::JsGeneric = JsValue>;",
            "pub fn a() -> A<Number, JsString>;",
            "pub fn b() -> B;",
            "pub fn new() -> D;",
            "pub fn d() -> D;",
        ] {
            assert!(out.contains(item), "no `{item}` in:\n{out}");
        }
    }
}
