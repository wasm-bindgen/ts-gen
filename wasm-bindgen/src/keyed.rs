//! Keyed members (CONVENTIONS.md, "Keyed members"): a `K in keyof M`
//! that types another parameter or the result by `M[K]` binds a second
//! time, its key a marker type naming the property that types the rest.
//!
//! The `_typed` twin wraps the plain binding, the erased reading: it
//! passes its marker's key, and its arguments as the types the plain one
//! takes, and casts what that one returns. It is the member read with its
//! key a type parameter that is no key, which an index reads as that
//! marker's value.
//!
//! The erased reading of a lookup in the result holds of a key alone, so
//! an overload of any string that takes what it does is the plain binding
//! in its place, and the twin wraps that one.

use std::cell::RefCell;
use std::collections::HashMap;

use proc_macro2::{TokenStream, TokenTree};
use quote::quote;
use ts_gen_abi::ir::{Bound, Decl, Ir, MemberKind, Param, Type, TypeParam, TypeRef};
use ts_gen_abi::keyed::{self, Map};
use ts_gen_abi::resolve::{Context, Location, Target, TypeDecl};

use crate::callables::{names, Owner};
use crate::decls::Mod;
use crate::generics::{inside, substituted};
use crate::names::{cased, fn_ident, ident, At};
use crate::naming::{naming_priority, rustify, Kind, LocalScope, Suffix};
use crate::overloads::{Arm, Given, Variant};
use crate::types::Pos;
use crate::wrappers::{Call, Function, Wrapper};
use crate::Gen;

/// The maps the twins emitted are over, and the twins of their subclasses.
pub(crate) struct Keyed<'a> {
    ir: &'a Ir,
    maps: RefCell<Vec<(Location, Option<usize>)>>,
    forwards: RefCell<Vec<(Location, TokenStream)>>,
}

/// What a twin emitted adds to the output beside itself.
pub(crate) struct Over {
    /// Its map: a declared one, or the parameter of a class by its place.
    map: (Location, Option<usize>),
    /// The twin as each class has it over the map it gives its parent.
    forwards: Vec<(Location, TokenStream)>,
}

impl<'a> Keyed<'a> {
    pub(crate) fn new(ir: &'a Ir) -> Keyed<'a> {
        Keyed {
            ir,
            maps: RefCell::default(),
            forwards: RefCell::default(),
        }
    }

    /// Keep what the twins among `wrappers`, which are emitted, add.
    pub(crate) fn keep<'w>(&self, wrappers: impl IntoIterator<Item = &'w mut Wrapper>) {
        let mut maps = self.maps.borrow_mut();
        for over in wrappers.into_iter().flat_map(|w| w.keyed.drain(..)) {
            if !maps.contains(&over.map) {
                maps.push(over.map);
            }
            self.forwards.borrow_mut().extend(over.forwards);
        }
    }
}

/// Whether `t` is the bare name `name`.
fn bare(t: &Type, name: &str) -> bool {
    matches!(t, Type::Named(r) if r.args.is_empty() && r.path.segments == [name])
}

/// Whether a marker's value states every index of `t` by the key `k`: a
/// chained or literal index has none, nor has one under a list or a
/// union, which the plain binding takes another way.
fn stateable(t: &Type, k: &str) -> bool {
    match t {
        Type::Index(m, key, _) => !matches!(**m, Type::Index(..)) && bare(key, k),
        Type::Nullable(t, _) => stateable(t, k),
        Type::Fn(f) => !f.rest && f.params.iter().chain([&f.result]).all(|t| stateable(t, k)),
        Type::Named(r) => r.args.iter().all(|t| stateable(t, k)),
        t => {
            let mut keyed = false;
            t.walk(&mut |t| keyed |= matches!(t, Type::Index(..) | Type::Lit(_)));
            !keyed
        }
    }
}

/// `within` with the first run of the tokens `from` in it as `to`.
fn replaced(within: &TokenStream, from: &TokenStream, to: &TokenStream) -> Option<TokenStream> {
    let within: Vec<TokenTree> = within.clone().into_iter().collect();
    let from: Vec<String> = from.clone().into_iter().map(|t| t.to_string()).collect();
    let same = |run: &[TokenTree]| run.iter().map(ToString::to_string).eq(from.iter().cloned());
    let at = within.windows(from.len().max(1)).position(same)?;
    let (before, after) = (&within[..at], &within[at + from.len()..]);
    Some(quote! { #(#before)* #to #(#after)* })
}

/// `generics` with `param` declared last.
fn declaring(generics: &TokenStream, param: TokenStream) -> TokenStream {
    let declared: Vec<TokenTree> = generics.clone().into_iter().collect();
    match declared.len() {
        0 => quote! { <#param> },
        n => {
            let declared = &declared[1..n - 1];
            quote! { <#(#declared)*, #param> }
        }
    }
}

/// `t` awaited, and whether it is a future.
fn awaited(t: &Type) -> (&Type, bool) {
    match t {
        Type::Future(t, _) => (t, true),
        t => (t, false),
    }
}

fn root(loc: &Location) -> Type {
    Type::Named(TypeRef {
        path: loc.absolute(),
        args: Vec::new(),
    })
}

/// Where the declaration at `loc` is declared.
fn beside(loc: &Location) -> At<'_> {
    let ns = loc.path.split_last().map_or(&[][..], |(_, ns)| ns);
    At {
        module: loc.module.as_deref(),
        ns: ns.iter().map(String::as_str).collect(),
    }
}

impl<'a> Gen<'a> {
    /// The class or interface `t` names bare, where the output has it
    /// outside any declared module: what a map and a marker's value are.
    fn handle_of(&self, t: &Type, cx: &Context<'_>) -> Option<Location> {
        let Type::Named(r) = t else { return None };
        let (loc, TypeDecl::Class(_)) = self.symbols.resolve_decl(&r.path, cx)? else {
            return None;
        };
        let has = self.symbols.lib_of(&r.path, cx).is_some() || self.surface.ty(&loc).is_some();
        (r.args.is_empty() && loc.module.is_none() && has).then_some(loc)
    }

    /// Whether the declared map at `loc` has a marker, a property a
    /// handle types: a key to call a twin over it with.
    fn marked(&self, loc: &Location) -> bool {
        let cx = Context::default();
        let handle = |p: &(String, Type)| self.handle_of(&p.1, &cx).is_some();
        let map = keyed::map(&self.symbols, &root(loc), &cx);
        matches!(map, Some(Map::Closed(props)) if props.iter().any(handle))
    }

    /// `m[k]` as the value of the marker `k`: a type parameter that is no
    /// key, which only a twin has.
    pub(crate) fn marker_value(
        &self,
        m: &Type,
        k: &Type,
        cx: &Context<'_>,
        at: &At<'_>,
    ) -> Option<TokenStream> {
        let Type::Named(r) = k else { return None };
        let param = matches!(self.symbols.resolve(&r.path, cx), Some(Target::TypeParam));
        if !param || keyed::is_key(&self.symbols, k, cx) {
            return None;
        }
        let (k, map) = (
            cased(Kind::Type, &r.path.segments[0]),
            self.map_ty(m, cx, at)?,
        );
        Some(quote! { <#k as MapKey<#map>>::Value })
    }

    /// The map `m` in Rust: a type parameter by name, a declaration as a
    /// reference to it reads.
    fn map_ty(&self, m: &Type, cx: &Context<'_>, at: &At<'_>) -> Option<TokenStream> {
        let Type::Named(r) = m else { return None };
        let param = matches!(self.symbols.resolve(&r.path, cx)?, Target::TypeParam);
        let named = param || self.handle_of(m, cx).is_some();
        self.ty(m, cx, at, Pos::Inner).ok().filter(|_| named)
    }

    /// The result `t` as a plain binding returns it, read erased, and
    /// whether under an `Option`, where it is a handle a twin casts to its
    /// marker's value: an enum the lookup states is none, nor is a list,
    /// and a `JsValue` is its own `null`.
    fn returned(&self, t: &Type, cx: &Context<'_>, at: &At<'_>) -> Option<(TokenStream, bool)> {
        let sym = &self.symbols;
        let (top, undefined, null) = sym.empties(&keyed::erased(sym, t, cx), cx);
        let handle = match &top {
            Type::Named(r) => {
                matches!(sym.resolve_decl(&r.path, cx), Some((_, TypeDecl::Class(_))))
            }
            top => *top == Type::Any,
        };
        if !handle {
            return None;
        }
        let read = |t: &Type| self.asked(|| self.ty(t, cx, at, Pos::Ret)).ok();
        let (erased, bare) = (read(t)?, read(&top)?.to_string());
        let optional = undefined || null;
        let read = match optional {
            true => format!("Option < {bare} >"),
            false => bare,
        };
        (erased.to_string() == read).then_some((erased, optional))
    }

    /// The `_typed` twin of `f`, a plain binding of the keyed member of
    /// `v` or of the overload that stands in for it, written in `cx`:
    /// none where it couldn't state the member.
    pub(crate) fn keyed_twin(
        &self,
        v: &Variant<'_>,
        owner: &Owner<'_>,
        f: &Function<'_>,
        generic: bool,
        cx: &Context<'_>,
        at: &At<'_>,
    ) -> Option<Wrapper> {
        let (m, args) = match &v.keyed {
            Some((m, args)) => (*m, args),
            None => (v.member, &v.args),
        };
        let (plain_cx, cx) = (&inside(cx, v.member), &inside(cx, m));
        let mut keys = m.tparams.iter().filter_map(|p| match &p.bound {
            Some(Bound::KeyOf(map)) => Some((p.name.as_str(), map)),
            _ => None,
        });
        let (Some((k, map)), None) = (keys.next(), keys.next()) else {
            return None;
        };
        let sym = &self.symbols;
        let plain = !Function::wrapped(f.slots) && f.read.is_none() && !f.private;
        let top = at.module.is_none() && at.ns.is_empty();
        let method = matches!(m.kind, MemberKind::Method(_));
        if !(plain && top && method) {
            return None;
        }
        let ((result, future), (given, promised)) = (awaited(&m.result), awaited(&v.member.result));
        let lowered = |t: &Type, cx: &Context<'_>| match t {
            Type::Unit | Type::Never => Some(String::new()),
            t => {
                let lowered = self.asked(|| self.ty(t, cx, at, Pos::Ret));
                lowered.ok().map(|t| t.to_string())
            }
        };
        // Another overload's binding is a promise where the keyed one
        // is and catches what that one throws, and returns a handle of
        // its own under the lookup's `Option`, or the type both return.
        let stands = v.keyed.is_some();
        if stands && (future != promised || m.throws.is_some() && v.member.throws.is_none()) {
            return None;
        }
        let returned = match keyed::is_keyed(sym, result, cx) {
            true => {
                let (erased, optional) = self
                    .returned(result, cx, at)
                    .filter(|_| stateable(result, k))?;
                let plain = match stands {
                    true => {
                        self.returned(given, plain_cx, at)
                            .filter(|r| r.1 == optional)?
                            .0
                    }
                    false => erased,
                };
                Some((plain, optional))
            }
            false if stands && lowered(result, cx) != lowered(given, plain_cx) => return None,
            false => None,
        };
        let marker = [TypeParam {
            name: "K".into(),
            bound: None,
            default: None,
        }];
        let tcx = cx.with_tparams(&marker);
        let slots = f.slots.iter().filter(|s| !s.receiver);
        let slots: Vec<_> = slots.zip(args).collect();
        if slots.len() != m.params.len() {
            return None;
        }
        // The key named outside an index is its string, as the plain
        // binding has it.
        let string = |t: &Type| match t {
            Type::Index(..) => Some(t.clone()),
            t => bare(t, k).then_some(Type::Str),
        };
        // The twin with each parameter `given` names read as given.
        let twin = |given: &HashMap<&str, Type>, call: Call| {
            let read = |t: &Type| substituted(&t.map(&string), given);
            let map = self.map_ty(&substituted(map, given), &tcx, at)?;
            let (mut declared, mut passed) = (Vec::new(), Vec::new());
            let (mut key, mut typed) = (false, false);
            for (s, a) in &slots {
                let (name, ty) = (&s.name, &s.ty);
                let p = m.params.iter().find(|p| p.name == a.name)?;
                if !key && bare(&p.ty, k) {
                    key = true;
                    passed.push(quote! { <K as MapKey<#map>>::KEY });
                    continue;
                }
                if !keyed::is_keyed(sym, &p.ty, cx) {
                    declared.push(quote! { #name: #ty });
                    passed.push(quote! { #name });
                    continue;
                }
                let read = Param {
                    ty: read(&p.ty),
                    ..p.clone()
                };
                let arms = stateable(&p.ty, k).then(|| self.arms(&read, false, &tcx, at));
                let Some(Ok(
                    [Arm {
                        given: Given::Param(value),
                        ..
                    }],
                )) = arms.as_ref().map(|a| a.as_deref())
                else {
                    return None;
                };
                // An enum the lookup states is no handle to cast to.
                let (top, ..) = sym.empties(&keyed::erased(sym, &p.ty, cx), cx);
                let decl = match &top {
                    Type::Named(r) => sym.resolve_decl(&r.path, cx),
                    _ => None,
                };
                if matches!(decl, Some((_, TypeDecl::Enum(_)))) {
                    return None;
                }
                // The plain binding takes the erased handle, by reference:
                // one it hoists an argument of, no cast infers.
                let shape = |t: &TokenStream| {
                    let t = t.to_string();
                    (t.starts_with("& "), t.starts_with("Option < & "))
                };
                let erased = a.arm.given.taken().map(|t| t.to_string());
                passed.push(match shape(ty) {
                    _ if shape(ty) != shape(value) || erased != Some(ty.to_string()) => {
                        return None
                    }
                    (true, _) => quote! { ::wasm_bindgen::JsCast::unchecked_ref(#name) },
                    (_, true) => quote! { #name.map(::wasm_bindgen::JsCast::unchecked_ref) },
                    _ => return None,
                });
                declared.push(quote! { #name: #value });
                typed = true;
            }
            let plain = fn_ident(f.name);
            let name = match f.name.strip_suffix("_promise") {
                Some(base) => fn_ident(&format!("{base}_typed_promise")),
                None => fn_ident(&format!("{}_typed", f.name)),
            };
            let (doc, cfg, bounds) = (f.doc, f.cfg, &f.bounds);
            let generics = declaring(&f.wrapper_generics, quote! { K: MapKey<#map> });
            let asyncness = f.asyncness.then(|| quote! { async });
            let awaited = f.asyncness.then(|| quote! { .await });
            let (this, callee) = match call {
                Call::Method => (Some(quote! { &self, }), quote! { self.#plain }),
                Call::Static => (None, quote! { Self::#plain }),
                Call::Free => (None, quote! { #plain }),
            };
            let mut body = quote! { #callee(#(#passed),*) #awaited };
            let mut ret = f.ret.clone();
            if let Some((erased, optional)) = &returned {
                let value = self.ty(&read(result), &tcx, at, Pos::Ret).ok()?;
                let plain = f.ret.as_ref()?;
                ret = Some(replaced(plain, erased, &value)?);
                // The promise handed back holds the value, and is the handle.
                let held = !f.asyncness && matches!(m.result, Type::Future(..));
                let caught = plain.to_string().starts_with("Result <");
                let into = quote! { ::wasm_bindgen::JsCast::unchecked_into };
                body = match (caught, *optional && !held) {
                    (false, false) => quote! { #into(#body) },
                    (true, true) => quote! { #body.map(|v| v.map(#into)) },
                    _ => quote! { #body.map(#into) },
                };
                typed = true;
            }
            let ret = ret.map(|r| quote! { -> #r });
            (key && typed).then(|| {
                quote! {
                    #cfg
                    #doc
                    pub #asyncness fn #name #generics (#this #(#declared),*) #ret #bounds {
                        #body
                    }
                }
            })
        };
        let marked: HashMap<&str, Type> = [(k, Type::named(["K"]))].into();
        let item = twin(&marked, f.call)?;
        // A map that is the class's parameter is in scope in the `impl`
        // over it alone.
        let class = match owner {
            Owner::Type { loc, tparams, .. } => Some((*loc, *tparams)),
            Owner::Free => None,
        };
        let place = class.and_then(|(_, ps)| ps.iter().position(|p| bare(map, &p.name)));
        let over = match (self.handle_of(map, cx), class, place) {
            (Some(declared), ..) if self.marked(&declared) => (declared, None),
            (None, Some((loc, _)), Some(_)) if generic => (loc.clone(), place),
            _ => return None,
        };
        // A subclass derefs to its parent at the parent's default map, so
        // it has the twin over the declared map it gives.
        let mut forwards = Vec::new();
        if let (Some((loc, params)), Some(i), Call::Method) = (class, place, f.call) {
            let names = |p: &TypeParam| {
                let types = slots.iter().map(|(s, _)| &s.ty).chain(&f.ret);
                types.into_iter().any(|t| names(t, &p.name))
            };
            for (sub, map) in self.extending(loc, i) {
                let mut given = marked.clone();
                given.insert(&params[i].name, map);
                let twin = twin(&given, Call::Method).filter(|_| !params.iter().any(names));
                forwards.extend(twin.map(|item| (sub, item)));
            }
        }
        Some(Wrapper {
            item,
            literal: false,
            generic,
            on: None,
            keyed: vec![Over {
                map: over,
                forwards,
            }],
            twin_of: Some(crate::overloads::js_name(m).to_string()),
        })
    }

    /// The classes without type parameters that extend the class at
    /// `parent`, each with the declared map it gives the parameter `i`.
    fn extending(&self, parent: &Location, i: usize) -> Vec<(Location, Type)> {
        let cx = Context::default();
        let mut out = Vec::new();
        for d in &self.keyed.ir.items {
            let Decl::Class(sub) = d else { continue };
            let loc = At::default().loc(&sub.name);
            let extends = |e: &&TypeRef| {
                let decl = self.symbols.resolve_decl(&e.path, &cx);
                decl.is_some_and(|(loc, _)| loc == *parent)
            };
            let map = sub.extends.iter().find(extends).and_then(|e| e.args.get(i));
            let own = sub.tparams.is_empty()
                && self.surface.ty(&loc).is_some()
                && !self.stands_for_external(sub, &loc);
            let map = map.and_then(|m| self.handle_of(m, &cx));
            if let (Some(map), true) = (map.filter(|m| self.marked(m)), own) {
                out.push((loc, root(&map)));
            }
        }
        out
    }

    /// `MapKey`, a module of markers for each declared map a twin can be
    /// called with, and the twins of the subclasses. A namespace's map has
    /// its module beside it, in `root`.
    pub(crate) fn keyed_support(&self, root: &mut Mod) -> TokenStream {
        let maps = self.keyed.maps.borrow();
        if maps.is_empty() {
            return quote! {};
        }
        // A map that is a class's parameter is each one a reference gives.
        let own = maps.iter().filter(|m| m.1.is_none());
        let mut declared: Vec<Location> = own.map(|m| m.0.clone()).collect();
        let mut given = |t: &Type, cx: &Context<'_>| {
            let Type::Named(r) = t else { return };
            let of = self.symbols.resolve_decl(&r.path, cx).map(|d| d.0);
            for (class, place) in maps.iter() {
                let map = place.filter(|_| of.as_ref() == Some(class));
                let map = map.and_then(|i| self.handle_of(r.args.get(i)?, cx));
                declared.extend(map.filter(|m| !declared.contains(m)));
            }
        };
        let cx = Context::default();
        for d in &self.keyed.ir.items {
            let (class, members) = match d {
                Decl::Class(c) => (Some(c), c.members.iter().collect()),
                Decl::Member(m) => (None, vec![m]),
                _ => continue,
            };
            let cx = class.map_or(cx.clone(), |c| cx.with_class(c));
            for e in class
                .iter()
                .flat_map(|c| c.extends.iter().chain(&c.implements))
            {
                given(&Type::Named(e.clone()), &cx);
            }
            for m in members {
                let cx = cx.with_tparams(&m.tparams);
                let types = m.params.iter().map(|p| &p.ty).chain([&m.result]);
                types.for_each(|t| t.walk(&mut |t| given(t, &cx)));
            }
        }
        let mut modules = Vec::new();
        for loc in &declared {
            let Some(module) = self.markers(loc) else {
                continue;
            };
            match self.rust_mod_at(&beside(loc)) {
                path if path.is_empty() => modules.push(module),
                path => root.push(&path, module),
            }
        }
        let mut subs: Vec<(&Location, Vec<&TokenStream>)> = Vec::new();
        let forwards = self.keyed.forwards.borrow();
        for (sub, twin) in forwards.iter() {
            match subs.iter_mut().find(|s| s.0 == sub) {
                Some(s) => s.1.push(twin),
                None => subs.push((sub, vec![twin])),
            }
        }
        let subs = subs.iter().map(|(sub, twins)| {
            let this = self.type_ident(sub);
            quote! {
                impl #this {
                    #(#twins)*
                }
            }
        });
        quote! {
            /// A key of the map `M`: the property it names, and the type
            /// of that property's value.
            pub trait MapKey<M: ?Sized> {
                type Value: ::wasm_bindgen::JsGeneric;
                const KEY: &'static str;
            }
            #(#modules)*
            #(#subs)*
        }
    }

    /// The module of the map at `loc`, a marker for each of its
    /// properties a handle types, as it stands beside the map. An open map
    /// has none: any string is a key of it.
    fn markers(&self, loc: &Location) -> Option<TokenStream> {
        let name = self.type_name(loc);
        let (at, map) = (beside(loc), root(loc));
        let cx = at.cx();
        let Some(Map::Closed(props)) = keyed::map(&self.symbols, &map, &cx) else {
            return None;
        };
        let map = self.ty(&map, &cx, &at, Pos::Inner).ok()?;
        let mut cased: Vec<String> = Vec::new();
        let mut keys = Vec::new();
        for (key, value) in &props {
            let Some(value) = self
                .handle_of(value, &cx)
                .and(self.ty(value, &cx, &at, Pos::Inner).ok())
            else {
                continue;
            };
            let mut marker = rustify(Kind::Type, key);
            if marker.is_empty() || marker.starts_with(|c: char| c.is_ascii_digit()) {
                marker.insert(0, '_');
            }
            cased.push(marker);
            keys.push((key, value));
        }
        // Keys that case alike are numbered as types are, the one spelled
        // as its marker first.
        let mut order: Vec<usize> = (0..keys.len()).collect();
        order.sort_by_key(|n| naming_priority(keys[*n].0, &cased[*n]));
        let mut scope = LocalScope::default();
        let mut taken = cased.clone();
        for n in order {
            taken[n] = scope.declare(&cased[n], Suffix::Pascal);
        }
        // A marker of a type's own name stands before it here, and a path
        // that leaves the map's module leaves this one first.
        let outer = |t: &TokenStream| {
            let first = t.clone().into_iter().next().map(|t| t.to_string());
            let outer = first.as_deref() == Some("super") || taken.contains(&t.to_string());
            outer.then(|| quote! { super:: })
        };
        let (of, link) = (outer(&map), format!("[`{name}`]"));
        let link = match &of {
            Some(_) => format!("{link}(super::{map})"),
            None => link,
        };
        let keys = keys.iter().zip(&taken).map(|((key, value), marker)| {
            let outer = outer(value);
            let (marker, doc) = (ident(marker), format!(" `{key}` of {link}."));
            quote! {
                #[doc = #doc]
                pub struct #marker;
                impl MapKey<#of #map> for #marker {
                    type Value = #outer #value;
                    const KEY: &'static str = #key;
                }
            }
        });
        let keys: Vec<TokenStream> = keys.collect();
        if keys.is_empty() {
            return None;
        }
        let module = ident(&rustify(Kind::Value, &name));
        let doc = format!(" The keys of [`{name}`].");
        Some(quote! {
            #[doc = #doc]
            pub mod #module {
                #[allow(unused_imports)]
                use super::*;
                #(#keys)*
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use crate::{rust, GenerateOptions};

    fn has(out: &str, item: &str) {
        let flat = |s: &str| s.split_whitespace().collect::<Vec<_>>().join(" ");
        assert!(flat(out).contains(&flat(item)), "no `{item}` in:\n{out}");
    }

    const MAP: &str = "ir 1;\nclass Signal { get kind(): str; }\nclass Message extends Signal { get data(): str; }\ninterface Signals { get message(): Message; get close(): Signal; get count(): f64; }\n";

    #[test]
    fn a_keyed_member_has_a_twin_wrapping_its_plain_binding() {
        let ir = format!("{MAP}class Port {{ on<T in keyof Signals>(type: T, handler: fn(Signals[T] = Any), once: bool) throws; }}\non<T in keyof Signals>(type: T, handler: fn(Signals[T] = Any)): future<unit>;");
        let out = rust(&ir, &GenerateOptions::new());
        has(&out, "impl Port { pub fn on_typed<K: MapKey<Signals>>( &self, handler: &Function<fn(<K as MapKey<Signals>>::Value) -> Undefined>, once: bool, ) -> Result<(), JsValue> { self.on( <K as MapKey<Signals>>::KEY, ::wasm_bindgen::JsCast::unchecked_ref(handler), once, ) }");
        // A function's stands beside it, and awaits as it does.
        has(&out, "pub async fn on_typed<K: MapKey<Signals>>( handler: &Function<fn(<K as MapKey<Signals>>::Value) -> Undefined>, ) -> Result<(), JsValue> { on( <K as MapKey<Signals>>::KEY, ::wasm_bindgen::JsCast::unchecked_ref(handler), ) .await }");
        has(&out, "pub fn on_typed_promise<K: MapKey<Signals>>(");
    }

    #[test]
    fn the_twins_of_each_callable_are_an_impl_of_their_own() {
        let ir = format!("{MAP}class Port {{ on<T in keyof Signals>(type: T, handler: fn(Signals[T] = Any)); on(type: str, other: Signal!); off<T in keyof Signals>(type: T, handler: fn(Signals[T] = Any)); }}");
        let out = rust(&ir, &GenerateOptions::new());
        has(&out, "impl Port { pub fn on_with_null(");
        has(&out, "} impl Port { pub fn on_typed<K: MapKey<Signals>>(");
        has(&out, "} impl Port { pub fn off_typed<K: MapKey<Signals>>(");
    }

    #[test]
    fn an_erased_lookup_is_the_type_it_states() {
        let ir = "ir 1;\nclass Signal {}\nclass Done extends Signal {}\nclass Progress<T> extends Signal {}\ninterface Signals { get done(): Done; get progress(): Progress<str>; get count(): f64; }\ninterface Handles { get done(): Done; get progress(): Progress<str>; }\nenum SignalsKind { Done(Done); Progress(Progress<str>); F64(f64); }\non<T in keyof Handles>(type: T, handler: fn(Handles[T] = Signal));\nlast<T in keyof Signals>(type: T): Signals[T] = SignalsKind;\nput<T in keyof Signals>(type: T, value: Signals[T] = SignalsKind);\nset<T in keyof Handles>(type: T, value: Handles[T] = Signal);";
        let out = rust(ir, &GenerateOptions::new());
        has(
            &out,
            "pub fn on(r#type: &str, handler: &Function<fn(Signal) -> Undefined>);",
        );
        has(&out, "pub fn last(r#type: &str) -> SignalsKind;");
        has(&out, "pub fn put(r#type: &str, value: &SignalsKind);");
        has(&out, "pub fn set(r#type: &str, value: &Signal);");
        // A marker's value casts to a handle, which an enum isn't.
        has(
            &out,
            "pub fn set_typed<K: MapKey<Handles>>(value: &<K as MapKey<Handles>>::Value) {",
        );
        assert!(!out.contains("put_typed"), "{out}");
    }

    #[test]
    fn a_declared_map_has_a_marker_for_each_property_a_handle_types() {
        let ir = format!("{MAP}on<T in keyof Signals>(type: T, handler: fn(Signals[T] = Any));");
        let out = rust(&ir, &GenerateOptions::new());
        has(&out, "pub trait MapKey<M: ?Sized> { type Value: ::wasm_bindgen::JsGeneric; const KEY: &'static str; }");
        // A marker of the value's own name stands before it in the module.
        has(&out, "pub mod signals { #[allow(unused_imports)] use super::*; #[doc = \" `message` of [`Signals`].\"] pub struct Message; impl MapKey<Signals> for Message { type Value = super::Message; const KEY: &'static str = \"message\"; }");
        has(
            &out,
            "impl MapKey<Signals> for Close { type Value = Signal;",
        );
        assert!(!out.contains("for Count"), "{out}");
    }

    #[test]
    fn a_map_with_no_marker_has_no_twin() {
        // A property under an empty has no marker, nor has an open map's.
        let ir = "ir 1;\nclass Signal {}\ninterface Signals { get close(): Signal!; get open(): Signal?; }\ninterface Open { @js(index) at(key: str): Signal?; }\nput<K in keyof Signals>(key: K, value: Signals[K] = Signal!);\non<K in keyof Signals>(key: K, handler: fn(Signals[K] = Signal?!));\nany<K in keyof Open>(key: K, handler: fn(Open[K] = Signal));\nclass Target<M = Any> { on<T in keyof M>(type: T, handler: fn(M[T] = Any)); }\nclass Port extends Target<Signals> {}";
        let out = rust(ir, &GenerateOptions::new());
        has(&out, "pub fn put(key: &str, value: &Signal);");
        has(
            &out,
            "pub fn any(key: &str, handler: &Function<fn(Signal) -> Undefined>);",
        );
        // The twin over a class's parameter is for the maps that have one.
        has(&out, "pub fn on_typed<K: MapKey<M>>(");
        for gone in ["MapKey<Signals>", "MapKey<Open>", "pub mod", "impl Port"] {
            assert!(!out.contains(gone), "{gone}:\n{out}");
        }
        // One marker is a key to call it with.
        let ir = ir.replace("get open(): Signal?;", "get open(): Signal;");
        let out = rust(&ir, &GenerateOptions::new());
        has(
            &out,
            "pub fn put_typed<K: MapKey<Signals>>(value: &<K as MapKey<Signals>>::Value) {",
        );
        has(&out, "impl Port { pub fn on_typed<K: MapKey<Signals>>(");
        has(&out, "pub mod signals { #[allow(unused_imports)] use super::*; #[doc = \" `open` of [`Signals`].\"] pub struct Open; impl MapKey<Signals> for Open { type Value = Signal; const KEY: &'static str = \"open\"; } }");
    }

    #[test]
    fn a_marker_named_as_its_map_stands_before_it() {
        let ir = "ir 1;\nclass E {}\ntype interface Keys { get keys(): E; get other(): E; }\non<K in keyof Keys>(key: K, handler: fn(Keys[K] = E));";
        let out = rust(ir, &GenerateOptions::new());
        has(&out, "pub fn on_typed<K: MapKey<Keys>>(");
        has(&out, "pub struct Keys; impl MapKey<super::Keys> for Keys { type Value = E; const KEY: &'static str = \"keys\"; }");
        has(
            &out,
            "pub struct Other; impl MapKey<super::Keys> for Other {",
        );
    }

    #[test]
    fn a_namespaced_map_has_its_markers_in_its_namespace() {
        let ir = "ir 1;\nclass E {}\nnamespace B { class Inner {} type interface Keys { get keys(): .E; get inner(): Inner; get count(): f64; } }\non<K in keyof B.Keys>(key: K, handler: fn(B.Keys[K] = Any));";
        let out = rust(ir, &GenerateOptions::new());
        has(&out, "pub fn on_typed<K: MapKey<b::Keys>>(");
        has(&out, "pub type Keys; } #[doc = \" The keys of [`Keys`].\"] pub mod keys { #[allow(unused_imports)] use super::*; #[doc = \" `keys` of [`Keys`](super::Keys).\"] pub struct Keys; impl MapKey<super::Keys> for Keys { type Value = super::super::E; const KEY: &'static str = \"keys\"; } #[doc = \" `inner` of [`Keys`](super::Keys).\"] pub struct Inner; impl MapKey<super::Keys> for Inner { type Value = super::Inner; const KEY: &'static str = \"inner\"; } } }");
    }

    #[test]
    fn markers_that_case_alike_are_numbered() {
        let ir = "ir 1;\nclass Signal { get kind(): str; }\ninterface Signals { get URL(): Signal; get Url(): Signal; get url(): Signal; }\non<T in keyof Signals>(type: T, handler: fn(Signals[T] = Any));";
        let out = rust(ir, &GenerateOptions::new());
        has(&out, "pub struct Url2; impl MapKey<Signals> for Url2 { type Value = Signal; const KEY: &'static str = \"URL\"; }");
        has(&out, "pub struct Url; impl MapKey<Signals> for Url { type Value = Signal; const KEY: &'static str = \"Url\"; }");
        has(&out, "pub struct Url3; impl MapKey<Signals> for Url3 { type Value = Signal; const KEY: &'static str = \"url\"; }");
    }

    #[test]
    fn a_subclass_has_the_twin_over_the_map_it_gives_its_parent() {
        let ir = format!("{MAP}class Target<M = Any> {{ on<T in keyof M>(type: T, handler: fn(M[T] = Any)); }}\nclass Port extends Target<Signals> {{}}\nclass Open extends Target {{}}");
        let out = rust(&ir, &GenerateOptions::new());
        has(&out, "impl<M: ::wasm_bindgen::JsGeneric> Target<M> { pub fn on_typed<K: MapKey<M>>( &self, handler: &Function<fn(<K as MapKey<M>>::Value) -> Undefined>, ) {");
        has(&out, "impl Port { pub fn on_typed<K: MapKey<Signals>>( &self, handler: &Function<fn(<K as MapKey<Signals>>::Value) -> Undefined>, ) { self.on(");
        // The map a reference gives has the markers, and an open one none.
        has(&out, "pub mod signals {");
        assert!(!out.contains("impl Open"), "{out}");
        let mono = GenerateOptions::new().experimental_generic_mono(true);
        has(
            &rust(&ir, &mono),
            "impl<M> Target<M> { pub fn on_typed<K: MapKey<M>>(",
        );
    }

    #[test]
    fn a_member_no_twin_states_keeps_the_plain_name_alone() {
        for member in [
            "on<T in keyof Signals>(type: T, handler: fn(Signals[T][\"kind\"] = Any));",
            "on<T in keyof Signals>(type: T, handlers: arr<fn(Signals[T] = Any)>);",
            "on<T in keyof Signals>(type: T, handler: fn(Signals[\"close\"]));",
            "on<T in keyof Signals, U>(type: T, handler: fn(Signals[T] = Any)): U;",
        ] {
            let ir = format!("{MAP}class Port {{ {member} }}");
            let out = rust(&ir, &GenerateOptions::new());
            assert!(!out.contains("MapKey"), "{member}:\n{out}");
        }
        let ir = format!(
            "{MAP}namespace NS {{ on<T in keyof Signals>(type: T, handler: fn(Signals[T] = Any)); }}"
        );
        assert!(!rust(&ir, &GenerateOptions::new()).contains("MapKey"));
    }

    const HANDLES: &str = "ir 1;\nclass Signal { get kind(): str; }\nclass Message extends Signal { get data(): str; }\ninterface Handles { get message(): Message; get close(): Signal; }\nclass List<T> { at(i: f64): T; }\n";

    #[test]
    fn a_lookup_in_the_result_is_the_marker_s_value() {
        let ir = format!("{HANDLES}class Port {{ make<K in keyof Handles>(type: K, deep: bool): Handles[K] = Signal throws; make(type: str, deep: bool): Signal throws; last<K in keyof Handles>(type: K): Handles[K] = Signal; }}");
        let out = rust(&ir, &GenerateOptions::new());
        has(
            &out,
            "pub fn make(this: &Port, r#type: &str, deep: bool) -> Result<Signal, JsValue>;",
        );
        has(&out, "impl Port { pub fn make_typed<K: MapKey<Handles>>( &self, deep: bool, ) -> Result<<K as MapKey<Handles>>::Value, JsValue> { self.make(<K as MapKey<Handles>>::KEY, deep) .map(::wasm_bindgen::JsCast::unchecked_into) } }");
        has(&out, "pub fn last_typed<K: MapKey<Handles>>(&self) -> <K as MapKey<Handles>>::Value { ::wasm_bindgen::JsCast::unchecked_into(self.last(<K as MapKey<Handles>>::KEY)) }");
        // The overload of any string is no key's, and has one binding.
        assert_eq!(out.matches("fn make").count(), 2, "{out}");
        has(&out, "impl MapKey<Handles> for Message { type Value = super::Message; const KEY: &'static str = \"message\"; }");
    }

    #[test]
    fn a_nullable_lookup_in_the_result_is_an_option_of_the_value() {
        let ir = format!("{HANDLES}class Port {{ find<K in keyof Handles>(type: K): (Handles[K] = Signal)! throws; peek<K in keyof Handles>(type: K): (Handles[K] = Signal)?; }}");
        let out = rust(&ir, &GenerateOptions::new());
        has(
            &out,
            "pub fn find(this: &Port, r#type: &str) -> Result<Option<Signal>, JsValue>;",
        );
        has(&out, "pub fn find_typed<K: MapKey<Handles>>( &self, ) -> Result<Option<<K as MapKey<Handles>>::Value>, JsValue> { self.find(<K as MapKey<Handles>>::KEY) .map(|v| v.map(::wasm_bindgen::JsCast::unchecked_into)) }");
        has(&out, "pub fn peek_typed<K: MapKey<Handles>>(&self) -> Option<<K as MapKey<Handles>>::Value> { self.peek(<K as MapKey<Handles>>::KEY) .map(::wasm_bindgen::JsCast::unchecked_into) }");
    }

    #[test]
    fn a_lookup_the_result_takes_as_an_argument_is_cast_with_it() {
        let ir = format!("{HANDLES}class Port {{ all<K in keyof Handles>(type: K): List<Handles[K] = Signal> throws; on<K in keyof Handles>(type: K, handler: fn(Handles[K] = Signal)): (List<Handles[K] = Signal>)!; }}");
        let out = rust(&ir, &GenerateOptions::new());
        has(
            &out,
            "pub fn all(this: &Port, r#type: &str) -> Result<List<Signal>, JsValue>;",
        );
        has(&out, "pub fn all_typed<K: MapKey<Handles>>( &self, ) -> Result<List<<K as MapKey<Handles>>::Value>, JsValue> { self.all(<K as MapKey<Handles>>::KEY) .map(::wasm_bindgen::JsCast::unchecked_into) }");
        // An argument's lookup is cast as it is where the result has none.
        has(&out, "pub fn on_typed<K: MapKey<Handles>>( &self, handler: &Function<fn(<K as MapKey<Handles>>::Value) -> Undefined>, ) -> Option<List<<K as MapKey<Handles>>::Value>> { self.on( <K as MapKey<Handles>>::KEY, ::wasm_bindgen::JsCast::unchecked_ref(handler), ) .map(::wasm_bindgen::JsCast::unchecked_into) }");
    }

    #[test]
    fn an_awaited_lookup_is_cast_once_awaited() {
        let ir =
            format!("{HANDLES}load<K in keyof Handles>(type: K): future<Handles[K] = Signal>;");
        let out = rust(&ir, &GenerateOptions::new());
        has(&out, "pub async fn load_typed<K: MapKey<Handles>>() -> Result<<K as MapKey<Handles>>::Value, JsValue> { load(<K as MapKey<Handles>>::KEY) .await .map(::wasm_bindgen::JsCast::unchecked_into) }");
        has(&out, "pub fn load_typed_promise<K: MapKey<Handles>>() -> Promise<<K as MapKey<Handles>>::Value> { ::wasm_bindgen::JsCast::unchecked_into(load_promise(<K as MapKey<Handles>>::KEY)) }");
    }

    #[test]
    fn a_subclass_has_the_twin_of_a_result_over_the_map_it_gives() {
        let ir = format!("{HANDLES}class Target<M = Any> {{ get<K in keyof M>(type: K): M[K] = Any; find<K in keyof M>(type: K): (M[K] = Any)!; }}\nclass Port extends Target<Handles> {{}}");
        let out = rust(&ir, &GenerateOptions::new());
        has(&out, "impl<M: ::wasm_bindgen::JsGeneric> Target<M> { pub fn get_typed<K: MapKey<M>>(&self) -> <K as MapKey<M>>::Value { ::wasm_bindgen::JsCast::unchecked_into(self.get(<K as MapKey<M>>::KEY)) } }");
        has(&out, "impl Port { pub fn get_typed<K: MapKey<Handles>>(&self) -> <K as MapKey<Handles>>::Value { ::wasm_bindgen::JsCast::unchecked_into(self.get(<K as MapKey<Handles>>::KEY)) } }");
        // A `JsValue` is its own `null`, which no cast of it keeps.
        assert!(!out.contains("find_typed"), "{out}");
    }

    #[test]
    fn a_result_no_cast_states_has_no_twin() {
        let map = "interface Mixed { get message(): Message; get count(): f64; }\nenum MixedKind { Message(Message); F64(f64); }\n";
        for member in [
            // An enum is no handle, nor is a list, and a key is its string.
            "last<K in keyof Mixed>(type: K): Mixed[K] = MixedKind;",
            "all<K in keyof Handles>(type: K): arr<Handles[K] = Signal>;",
            "kind<K in keyof Handles>(type: K): Handles[K][\"kind\"] = str;",
            "name<K in keyof Handles>(type: K): K;",
            "both<K in keyof Handles>(type: K): tuple<Handles[K] = Signal, K>;",
        ] {
            let ir = format!("{HANDLES}{map}class Port {{ {member} }}");
            let out = rust(&ir, &GenerateOptions::new());
            assert!(!out.contains("MapKey"), "{member}:\n{out}");
        }
    }

    const TAGS: &str = "ir 1;\nclass Tag {}\nclass Html extends Tag {}\nclass Anchor extends Html {}\nclass Canvas extends Html {}\ninterface Tags { get a(): Anchor; get canvas(): Canvas; }\nclass List<T> {}\n";

    #[test]
    fn an_overload_of_any_string_is_the_plain_binding_of_a_keyed_member() {
        let ir = format!("{TAGS}class Page {{ /// Finds one.\n find<K in keyof Tags>(selectors: K): (Tags[K] = Html)! throws; find<E: Tag = Tag>(selectors: str): E! throws; all<K in keyof Tags>(selectors: K): List<Tags[K] = Html>; all<E: Tag = Tag>(selectors: str): List<E>; load<K in keyof Tags>(tag: K): future<Tags[K] = Html>; load(tag: str): future<Tag>; }}");
        let out = rust(&ir, &GenerateOptions::new());
        // The lookup read erased holds of a key alone: a string is no `Html`.
        has(&out, "#[doc = \" Finds one.\"] #[wasm_bindgen(method, catch)] pub fn find(this: &Page, selectors: &str) -> Result<Option<Tag>, JsValue>;");
        has(&out, "#[doc = \" Finds one.\"] pub fn find_typed<K: MapKey<Tags>>( &self, ) -> Result<Option<<K as MapKey<Tags>>::Value>, JsValue> { self.find(<K as MapKey<Tags>>::KEY) .map(|v| v.map(::wasm_bindgen::JsCast::unchecked_into)) }");
        has(
            &out,
            "pub fn all(this: &Page, selectors: &str) -> List<Tag>;",
        );
        has(&out, "pub fn all_typed<K: MapKey<Tags>>(&self) -> List<<K as MapKey<Tags>>::Value> { ::wasm_bindgen::JsCast::unchecked_into(self.all(<K as MapKey<Tags>>::KEY)) }");
        has(
            &out,
            "pub async fn load(this: &Page, tag: &str) -> Result<Tag, JsValue>;",
        );
        has(&out, "pub async fn load_typed<K: MapKey<Tags>>(&self) -> Result<<K as MapKey<Tags>>::Value, JsValue> { self.load(<K as MapKey<Tags>>::KEY) .await .map(::wasm_bindgen::JsCast::unchecked_into) }");
        has(&out, "pub fn load_typed_promise<K: MapKey<Tags>>(&self) -> Promise<<K as MapKey<Tags>>::Value> { ::wasm_bindgen::JsCast::unchecked_into(self.load_promise(<K as MapKey<Tags>>::KEY)) }");
        // The marker's twin has the name one leaving `E` open would.
        for name in ["fn find", "fn all"] {
            assert_eq!(out.matches(name).count(), 2, "{name}:\n{out}");
        }
        assert!(!out.contains("Html>"), "{out}");
    }

    #[test]
    fn an_overload_of_any_string_is_the_plain_binding_under_any_name() {
        let ir = format!("{TAGS}class Page {{ closest<K in keyof Tags>(selector: K): (Tags[K] = Html)!; closest(selectors: str): Tag!; }}\nfind<K in keyof Tags>(selector: K): Tags[K] = Html;\nfind(selectors: str): Tag;");
        let out = rust(&ir, &GenerateOptions::new());
        has(
            &out,
            "pub fn closest(this: &Page, selectors: &str) -> Option<Tag>;",
        );
        has(&out, "pub fn closest_typed<K: MapKey<Tags>>(&self) -> Option<<K as MapKey<Tags>>::Value> { self.closest(<K as MapKey<Tags>>::KEY) .map(::wasm_bindgen::JsCast::unchecked_into) }");
        has(&out, "pub fn find(selectors: &str) -> Tag;");
        has(&out, "pub fn find_typed<K: MapKey<Tags>>() -> <K as MapKey<Tags>>::Value { ::wasm_bindgen::JsCast::unchecked_into(find(<K as MapKey<Tags>>::KEY)) }");
        assert!(!out.contains("_with_selectors"), "{out}");
    }

    #[test]
    fn an_overload_of_any_string_is_the_plain_binding_beside_a_literal() {
        let ir = format!("{TAGS}class Shape extends Tag {{}}\nclass Circle extends Shape {{}}\ninterface Shapes {{ get circle(): Circle; }}\nclass Page {{ make<K in keyof Tags>(ns: NsHtml, tag: K): Tags[K] = Html; make(ns: NsHtml, tag: str): Tag; make<K in keyof Shapes>(ns: NsSvg, tag: K): Shapes[K] = Circle; make(ns: NsSvg, tag: str): Shape; make(ns: str, tag: str): Tag; }}\nenum NsHtml {{ @js(\"html\") Html; }}\nenum NsSvg {{ @js(\"svg\") Svg; }}");
        let out = rust(&ir, &GenerateOptions::new());
        // Each literal's binding is its own, and passes a constant, so it
        // has no twin.
        has(&out, "pub fn make_html(&self, tag: &str) -> Tag {");
        has(&out, "pub fn make_svg(&self, tag: &str) -> Shape {");
        has(
            &out,
            "pub fn make(this: &Page, ns: &str, tag: &str) -> Tag;",
        );
        assert_eq!(out.matches("fn make").count(), 3, "{out}");
        assert!(!out.contains("MapKey"), "{out}");
    }

    #[test]
    fn a_keyed_member_with_no_overload_of_its_parameters_is_read_erased() {
        let ir = format!("{TAGS}class Page {{ make<K in keyof Tags>(tag: K): Tags[K] = Html; make(tag: str, deep: bool): Tag; one<K in keyof Tags>(tag: K): Tags[K] = Html; }}");
        let out = rust(&ir, &GenerateOptions::new());
        has(&out, "pub fn make(this: &Page, tag: &str) -> Html;");
        has(
            &out,
            "pub fn make_with_deep(this: &Page, tag: &str, deep: bool) -> Tag;",
        );
        has(&out, "pub fn make_typed<K: MapKey<Tags>>(&self) -> <K as MapKey<Tags>>::Value { ::wasm_bindgen::JsCast::unchecked_into(self.make(<K as MapKey<Tags>>::KEY)) }");
        has(&out, "pub fn one(this: &Page, tag: &str) -> Html;");
    }

    #[test]
    fn a_twin_wraps_an_overload_of_any_string_it_can_cast_the_result_of() {
        // A result that is no handle, one under another empty, and a throw
        // the plain binding doesn't catch leave the plain name alone.
        for (member, plain) in [
            ("count<K in keyof Tags>(tag: K): Tags[K] = Html; count(tag: str): f64;", "pub fn count(this: &Page, tag: &str) -> f64;"),
            ("get<K in keyof Tags>(tag: K): Tags[K] = Html; get(tag: str): Tag!;", "pub fn get(this: &Page, tag: &str) -> Option<Tag>;"),
            ("put<K in keyof Tags>(tag: K): Tags[K] = Html throws; put(tag: str): Tag;", "pub fn put(this: &Page, tag: &str) -> Tag;"),
            ("on<K in keyof Tags>(tag: K, f: fn(Tags[K] = Html)): bool; on(tag: str, f: fn(Html)): f64;", "pub fn on(this: &Page, tag: &str, f: &Function<fn(Html) -> Undefined>) -> f64;"),
        ] {
            let ir = format!("{TAGS}class Page {{ {member} }}");
            let out = rust(&ir, &GenerateOptions::new());
            has(&out, plain);
            assert!(!out.contains("MapKey"), "{member}:\n{out}");
        }
        // An argument's lookup is cast to what the string's overload takes.
        let ir = format!("{TAGS}class Page {{ on<K in keyof Tags>(tag: K, f: fn(Tags[K] = Html)): bool; on(tag: str, f: fn(Html)): bool throws; }}");
        let out = rust(&ir, &GenerateOptions::new());
        has(&out, "pub fn on_typed<K: MapKey<Tags>>( &self, f: &Function<fn(<K as MapKey<Tags>>::Value) -> Undefined>, ) -> Result<bool, JsValue> { self.on( <K as MapKey<Tags>>::KEY, ::wasm_bindgen::JsCast::unchecked_ref(f), ) }");
    }

    #[test]
    fn the_key_named_outside_an_index_is_its_string_in_the_twin() {
        let ir = format!("{MAP}pick<K in keyof Signals>(key: K, handler: fn(Signals[K] = Any) -> K);\nall<K in keyof Signals>(key: K, others: arr<K>, value: Signals[K] = Any);\nclass Pair<A, B> {{}}\nboth<T in keyof Signals>(key: T, handler: fn(Signals[T] = Any) -> T): Pair<T, Signals[T] = Any>;");
        let out = rust(&ir, &GenerateOptions::new());
        has(&out, "pub fn pick_typed<K: MapKey<Signals>>( handler: &Function<fn(<K as MapKey<Signals>>::Value) -> JsString>, ) {");
        has(&out, "pub fn all_typed<K: MapKey<Signals>>(others: &[String], value: &<K as MapKey<Signals>>::Value) {");
        // Under any name of the key, and in the result.
        has(&out, "pub fn both_typed<K: MapKey<Signals>>( handler: &Function<fn(<K as MapKey<Signals>>::Value) -> JsString>, ) -> Pair<JsString, <K as MapKey<Signals>>::Value> {");
        let mono = GenerateOptions::new().experimental_generic_mono(true);
        let out = rust(&ir, &mono);
        has(&out, "others: &[impl ::wasm_bindgen::JsStringLike],");
    }

    #[test]
    fn an_optional_argument_naming_a_key_stays_optional() {
        let ir = format!("{MAP}interface Handles {{ get message(): Message; get close(): Signal; }}\nclass Port {{ on<T in keyof Signals>(type: T, handler: fn(Signals[T] = Any)?); f<K in keyof Handles>(key: K, w: K?, x: (Handles[K] = Signal)?); g<K in keyof Signals>(key: K, x: arr<K>?); }}\nclass Target<M = Any> {{ on<T in keyof M>(type: T, handler: fn(M[T] = Any)?); p<T in keyof M>(type: T, v: (M[T] = Any)?, w: M?); }}");
        let out = rust(&ir, &GenerateOptions::new());
        has(&out, "pub fn on(this: &Port, r#type: &str, handler: Option<&Function<fn(JsValue) -> Undefined>>);");
        has(
            &out,
            "pub fn f(this: &Port, key: &str, w: Option<&str>, x: Option<&Signal>);",
        );
        has(
            &out,
            "pub fn g(this: &Port, key: &str, x: Option<&[String]>);",
        );
        has(&out, "pub fn on_typed<K: MapKey<Signals>>( &self, handler: Option<&Function<fn(<K as MapKey<Signals>>::Value) -> Undefined>>, ) { self.on( <K as MapKey<Signals>>::KEY, handler.map(::wasm_bindgen::JsCast::unchecked_ref), ) }");
        has(&out, "pub fn f_typed<K: MapKey<Handles>>( &self, w: Option<&str>, x: Option<&<K as MapKey<Handles>>::Value>, ) {");
        // An open map's value is any value, which is `undefined` itself,
        // and a parameter that is no key stays open.
        has(&out, "pub fn on<M: ::wasm_bindgen::JsGeneric>( this: &Target<M>, r#type: &str, handler: Option<&Function<fn(JsValue) -> Undefined>>, );");
        has(&out, "pub fn p<M: ::wasm_bindgen::JsGeneric>(this: &Target<M>, r#type: &str, v: &JsValue, w: &M);");
        let mono = GenerateOptions::new().experimental_generic_mono(true);
        let out = rust(&ir, &mono);
        has(&out, "pub fn f( this: &Port, key: impl ::wasm_bindgen::JsStringLike, w: Option<&str>, x: Option<&Signal>, );");
    }
}
