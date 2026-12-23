//! The IR's declarations as Rust items, in the IR's order: a namespace
//! and a `module` block as a Rust module, a class or interface as an
//! `extern "C"` block of its type and members.

use proc_macro2::TokenStream;
use quote::quote;
use std::collections::{HashMap, VecDeque};

use ts_gen_abi::ir::{Class, ClassKind, Decl, JsEntry, Member, MemberKind, Type, TypeRef};
use ts_gen_abi::resolve::{Context, Location, TypeDecl};
use ts_gen_abi::surface::Held;

use crate::callables::Owner;
use crate::dictionaries::{is_object_new, redeclared, Setter};
use crate::families::Family;
use crate::generics::Reading;
use crate::names::{cased, ident, js_namespace_attr, needs_js_name, At};
use crate::naming::{rustify, Kind};
use crate::overloads::{js_name, Variant};
use crate::scopes::{Key, Naming, Scope, Value};
use crate::types::Pos;
use crate::wrappers::Binding;
use crate::Gen;

/// A Rust module's items, with the modules inside it where each is first
/// declared.
#[derive(Default)]
pub(crate) struct Mod {
    entries: Vec<Entry>,
    /// `#[deprecated]`, of a namespace or a module that is.
    deprecated: Option<TokenStream>,
    /// The module's doc: its namespace's JSDoc, or what a module
    /// declaration's specifier says of it.
    doc: Option<String>,
}

enum Entry {
    Item(TokenStream),
    Mod(String, Mod),
    /// Another name of a module beside it. A module rather than a
    /// `pub use`, which would import a function of the name too.
    Alias(String, String),
}

/// The types a class or interface is upcast to ([`Gen::ancestors`]).
#[derive(Default)]
struct Ancestors {
    /// What it extends, and what each of those extends, nearest first.
    chain: Vec<TypeRef>,
    /// How many of `chain` are its own parents.
    direct: usize,
    /// What it, or a class of its chain, implements, and what each of
    /// those extends.
    implemented: Vec<TypeRef>,
}

impl Mod {
    fn child(&mut self, name: &str) -> &mut Mod {
        let found = self
            .entries
            .iter()
            .position(|e| matches!(e, Entry::Mod(n, _) if n == name));
        let i = found.unwrap_or_else(|| {
            self.entries
                .push(Entry::Mod(name.to_string(), Mod::default()));
            self.entries.len() - 1
        });
        match &mut self.entries[i] {
            Entry::Mod(_, m) => m,
            Entry::Item(_) | Entry::Alias(..) => unreachable!(),
        }
    }

    fn at(&mut self, path: &[String]) -> &mut Mod {
        path.iter().fold(self, |m, name| m.child(name))
    }

    fn is_empty(&self) -> bool {
        self.entries.iter().all(|e| match e {
            Entry::Item(item) => item.is_empty(),
            Entry::Mod(_, m) => m.is_empty(),
            Entry::Alias(..) => true,
        })
    }

    pub(crate) fn tokens(&self) -> TokenStream {
        let entries = self.entries.iter().map(|e| match e {
            Entry::Item(t) => t.clone(),
            Entry::Mod(_, m) if m.is_empty() => quote! {},
            Entry::Alias(alias, of) => {
                let (alias, of) = (ident(alias), ident(of));
                quote! {
                    pub mod #alias {
                        pub use super::#of::*;
                    }
                }
            }
            Entry::Mod(name, m) => {
                let id = ident(name);
                let inner = m.tokens();
                let deprecated = &m.deprecated;
                let doc = crate::callables::doc(&m.doc);
                quote! {
                    #doc
                    #deprecated
                    pub mod #id {
                        #[allow(unused_imports)]
                        use super::*;
                        #inner
                    }
                }
            }
        });
        quote! { #(#entries)* }
    }
}

/// Whether `a` and `b` are overloads of one callable: one kind and JS
/// name, or one element access.
fn same_callable(a: &Member, b: &Member) -> bool {
    // A constructor named for the constant it passes makes the call of
    // the unnamed one: one that builds an object, or that a variable
    // runs, is its own.
    let own = |m: &Member| {
        let mut js = m.meta.attrs.js.iter();
        js.any(|e| matches!(e, JsEntry::Object(_) | JsEntry::New(_)))
    };
    let same = std::mem::discriminant(&a.kind) == std::mem::discriminant(&b.kind);
    let constructs = matches!(a.kind, MemberKind::New(_)) && !own(a) && !own(b);
    let named = js_name(a) == js_name(b) && a.indexing() == b.indexing();
    same && (constructs || named) && a.is_static == b.is_static
}

/// The name the bindings of the overload set of `primary` are named
/// from: the one `scope` holds for `key`, else its JS name's.
pub(crate) fn member_base(primary: &Member, scope: &Scope, key: Option<&Key>) -> String {
    let js = rustify(Kind::Value, js_name(primary));
    match &primary.kind {
        MemberKind::New(_) => "new".to_string(),
        MemberKind::Set(_) => key
            .and_then(|k| scope.setter(k))
            .unwrap_or(format!("set_{js}")),
        _ => key.and_then(|k| scope.base(k)).unwrap_or(js),
    }
}

/// The members of one JS name and kind: an overload set.
pub(crate) fn overloads<'m>(members: impl Iterator<Item = &'m Member>) -> Vec<Vec<&'m Member>> {
    let mut sets: Vec<Vec<&Member>> = Vec::new();
    for m in members {
        match sets.iter_mut().find(|s| same_callable(s[0], m)) {
            Some(set) => set.push(m),
            None => sets.push(vec![m]),
        }
    }
    sets
}

/// The member `m` of `class`, or of the container at `at`, as a warning
/// names it: by its module, its path and its JS name, and an accessor's
/// form.
fn site(m: &Member, class: Option<&Class>, at: &At<'_>) -> (String, &'static str) {
    let module = at.module.map(|m| format!("{m}:")).unwrap_or_default();
    // A symbol-keyed member by its key, `[Symbol.iterator]`.
    let js = crate::calls::js_name(m);
    let name = match (&m.kind, class) {
        (MemberKind::New(_), Some(c)) => c.name.as_str(),
        _ => js.as_str(),
    };
    let path = at.ns.iter().copied().chain(class.map(|c| c.name.as_str()));
    let path: Vec<&str> = path.chain([name]).collect();
    let form = match (&m.kind, class, m.is_static) {
        (MemberKind::Get(_) | MemberKind::Set(_), None, _) => " (Variable)",
        (MemberKind::Get(_), _, false) => " (Get)",
        (MemberKind::Get(_), _, true) => " (StaticGet)",
        (MemberKind::Set(_), _, false) => " (Set)",
        (MemberKind::Set(_), _, true) => " (StaticSet)",
        _ => "",
    };
    (format!("{module}{}", path.join(".")), form)
}

impl<'a> Gen<'a> {
    /// The declarations `items` of `at`, into `root`.
    pub(crate) fn declare(&self, items: &'a [Decl], at: &At<'a>, root: &mut Mod) {
        let path = self.rust_mod_at(at);
        let mut functions: Vec<&Member> = Vec::new();
        for d in items {
            match d {
                Decl::Namespace(n) => {
                    let inner = at.inside(&n.name);
                    self.declare(&n.items, &inner, root);
                    if let Some(e) = Self::merged(items, &n.name) {
                        self.statics(e, at, root);
                    }
                    let inner = self.rust_mod_at(&inner);
                    let Some((of, outer)) = inner.split_last() else {
                        continue;
                    };
                    if root.at(&inner).is_empty() {
                        continue;
                    }
                    let module = root.at(&inner);
                    if module.doc.is_none() {
                        module.doc = n.meta.doc.clone();
                    }
                    if let Some(deprecated) = self.deprecated(&n.meta) {
                        root.at(&inner).deprecated = Some(deprecated);
                    }
                    let outer = root.at(outer);
                    for alias in self.names.mod_aliases(&at.loc(&n.name)) {
                        let named = |e: &Entry| match e {
                            Entry::Mod(name, _) | Entry::Alias(name, _) => name == alias,
                            Entry::Item(_) => false,
                        };
                        if !outer.entries.iter().any(named) {
                            outer.entries.push(Entry::Alias(alias.clone(), of.clone()));
                        }
                    }
                }
                Decl::Module(m) => {
                    let inner = At {
                        module: Some(&m.spec),
                        ns: Vec::new(),
                    };
                    self.declare(&m.items, &inner, root);
                    // The library's own module is the root, and no `mod`.
                    let inner = self.rust_mod_at(&inner);
                    if let Some((_, parent)) = inner.split_last() {
                        if !root.at(&inner).is_empty() {
                            if let Some(deprecated) = self.deprecated(&m.meta) {
                                root.at(&inner).deprecated = Some(deprecated);
                            }
                        }
                        let doc = m
                            .meta
                            .doc
                            .clone()
                            .unwrap_or_else(|| format!("Bindings of the `{}` module.", m.spec));
                        root.at(&inner).doc.get_or_insert(doc);
                        // `cloudflare:email` is the module `email` of a
                        // module `cloudflare` the specifier's scheme names.
                        if let (Some((scheme, _)), false) =
                            (m.spec.split_once(':'), parent.is_empty())
                        {
                            let doc = format!("Bindings of the `{scheme}:` modules.");
                            root.at(parent).doc.get_or_insert(doc);
                        }
                    }
                }
                Decl::Class(c) => {
                    let loc = at.loc(&c.name);
                    let Some(held) = self.surface.ty(&loc) else {
                        continue;
                    };
                    if self.stands_for_external(c, &loc) || self.is_record(&loc, c) {
                        continue;
                    }
                    // The module is entered before its items are made, so
                    // it stands where it is first declared.
                    root.at(&path);
                    let item = self.class(c, at, held);
                    root.at(&path).entries.push(Entry::Item(item));
                    for (to, item) in self.constructor_variables(c, at) {
                        let to = self.rust_mod_at(&to);
                        root.at(&to).entries.push(Entry::Item(item));
                    }
                }
                Decl::Enum(e) => {
                    // The namespace it merges with holds its statics.
                    let merges = |d: &Decl| matches!(d, Decl::Namespace(n) if n.name == e.name);
                    if !items.iter().any(merges) {
                        self.statics(e, at, root);
                    }
                    // One the output doesn't declare is warned of in
                    // nothing.
                    if self.surface.ty(&at.loc(&e.name)).is_none() {
                        continue;
                    }
                    let item = self.enumeration(e, at);
                    if !item.is_empty() {
                        root.at(&path).entries.push(Entry::Item(item));
                    }
                }
                Decl::Alias(a) => {
                    if self.surface.ty(&at.loc(&a.name)).is_none() {
                        continue;
                    }
                    match self.alias_item(a, at) {
                        // An alias its uses read through declares nothing.
                        Ok(item) if item.is_empty() => {}
                        Ok(item) => root.at(&path).entries.push(Entry::Item(item)),
                        Err(why) => self.not_bound(&a.name, &why),
                    }
                }
                // An `export` is the language's to define: nothing imports it.
                Decl::Member(m) if m.export => {}
                Decl::Member(m) if matches!(m.kind, MemberKind::Const(..)) => {
                    if self.surface.value(&at.loc(m.kind.name().unwrap_or(""))) {
                        self.constants(m, at, root);
                    }
                }
                Decl::Member(m) => {
                    if !self.surface.value(&at.loc(m.kind.name().unwrap_or(""))) {
                        continue;
                    }
                    root.at(&path);
                    if !functions.iter().any(|f| same_callable(f, m)) {
                        let set = items.iter().filter_map(|d| match d {
                            Decl::Member(o) if !o.export && same_callable(o, m) => Some(o),
                            _ => None,
                        });
                        self.functions(&set.collect::<Vec<_>>(), at, root);
                    }
                    functions.push(m);
                }
            }
        }
    }

    /// The features of each type of `items`, by where the output
    /// declares it, and every feature `items` state.
    pub(crate) fn features_stated(&self, items: &[Decl]) -> crate::gates::Stated {
        fn types(gen: &Gen<'_>, items: &[Decl], at: &At<'_>, stated: &mut crate::gates::Stated) {
            for d in items {
                let (name, meta) = match d {
                    Decl::Namespace(n) => {
                        stated.all.extend(n.meta.attrs.feature.iter().cloned());
                        types(gen, &n.items, &at.inside(&n.name), stated);
                        continue;
                    }
                    Decl::Module(m) => {
                        stated.all.extend(m.meta.attrs.feature.iter().cloned());
                        let inner = At {
                            module: Some(&m.spec),
                            ns: Vec::new(),
                        };
                        types(gen, &m.items, &inner, stated);
                        continue;
                    }
                    Decl::Class(c) => {
                        let members = c.members.iter().flat_map(|m| &m.meta.attrs.feature);
                        stated.all.extend(members.cloned());
                        (&c.name, &c.meta)
                    }
                    Decl::Enum(e) => (&e.name, &e.meta),
                    Decl::Alias(a) => (&a.name, &a.meta),
                    Decl::Member(m) => {
                        stated.all.extend(m.meta.attrs.feature.iter().cloned());
                        continue;
                    }
                };
                stated.all.extend(meta.attrs.feature.iter().cloned());
                if meta.attrs.feature.is_empty() {
                    continue;
                }
                let module = gen.rust_mod_at(at);
                let module = module.iter().map(|m| ident(m).to_string()).collect();
                let declared = gen.type_ident(&at.loc(name)).to_string();
                let features = meta.attrs.feature.clone();
                stated.types.insert((module, declared), features);
            }
        }
        let mut stated = crate::gates::Stated::default();
        types(self, items, &At::default(), &mut stated);
        stated
    }

    /// The bindings of the overload set `set` of functions of `at`, into
    /// `root`.
    pub(crate) fn functions(&self, set: &[&Member], at: &At<'_>, root: &mut Mod) {
        let Some(m) = set.first() else {
            return;
        };
        let path = self.rust_mod_at(at);
        let scope = self.names.values(&path);
        // One set of bindings for each name the module exports it under.
        for form in self.forms(m, at) {
            let module = at.module.map(Into::into);
            let setter = matches!(m.kind, MemberKind::Set(_));
            let value = Value::of(m);
            let key = Key::Value(module, self.js_namespace(at), form.js, value);
            // A redeclared variable is bound once.
            if value == Value::Variable && !scope.first(&key, setter) {
                continue;
            }
            // Each binding of a function stands in a block of its own.
            let owner = Owner::Free;
            // A keyed twin follows every binding of the set.
            let mut twins = Vec::new();
            for mut f in self.members(set, &owner, None, at, scope, Some(&key), &mut Vec::new()) {
                let keyed = f.wrapper.as_ref().is_some_and(|w| !w.keyed.is_empty());
                self.keyed.keep(&mut f.wrapper);
                let block = self.extern_block(at, f.import);
                let (beside, twin) = match f.wrapper.map(|w| w.item) {
                    w if keyed => (None, w),
                    w => (w, None),
                };
                let item = quote! { #block #beside };
                root.at(&path).entries.push(Entry::Item(item));
                twins.extend(twin.map(Entry::Item));
            }
            root.at(&path).entries.extend(twins);
        }
    }

    /// The constant `m` of `at`, a module's, into `root`: a `pub const`
    /// under each name its module exports it by.
    pub(crate) fn constants(&self, m: &Member, at: &At<'_>, root: &mut Mod) {
        let path = self.rust_mod_at(at);
        let scope = self.names.values(&path);
        for form in self.forms(m, at) {
            let module = at.module.map(Into::into);
            let key = Key::Value(module, self.js_namespace(at), form.js, Value::Const);
            let Some(name) = scope.constant(&key) else {
                continue;
            };
            let item = self.constant(m, &name, None, at);
            root.at(&path).entries.push(Entry::Item(item));
        }
    }

    /// The constant `m` as a `pub const` named `name`: its value is the
    /// IR's, so it has no import.
    fn constant(&self, m: &Member, name: &str, class: Option<&Class>, at: &At<'_>) -> TokenStream {
        let bound = match (&m.kind, &m.result) {
            (MemberKind::Const(_, value), Type::Scalar(s)) => crate::types::constant(*s, value),
            _ => None,
        };
        let Some((ty, value)) = bound else {
            let (of, form) = site(m, class, at);
            let why = "a constant that is no number of a number type";
            self.skipped(&of, form, why, false);
            return quote! {};
        };
        let doc = self.documented(&m.meta);
        let features = crate::gates::feature_attr(&m.meta.attrs.feature);
        let name = ident(name);
        quote! {
            #features
            #doc
            pub const #name: #ty = #value;
        }
    }

    /// `items` in an `extern "C"` block of `at`.
    pub(crate) fn extern_block(&self, at: &At<'_>, items: TokenStream) -> TokenStream {
        let mut attrs = Vec::new();
        attrs.extend(at.module.map(|m| quote! { module = #m }));
        if self.options.experimental_generic_mono {
            attrs.push(quote! { experimental_generic_mono });
        }
        let attr = match attrs.is_empty() {
            true => quote! { #[wasm_bindgen] },
            false => quote! { #[wasm_bindgen(#(#attrs),*)] },
        };
        quote! {
            #attr
            extern "C" {
                #items
            }
        }
    }

    /// The bindings of one overload set, the first under the bare name.
    #[allow(clippy::too_many_arguments)]
    fn members<'m>(
        &self,
        set: &[&'m Member],
        owner: &Owner<'_>,
        class: Option<&Class>,
        at: &At<'_>,
        scope: &Scope,
        key: Option<&Key>,
        setters: &mut Vec<Setter<'m>>,
    ) -> Vec<Binding> {
        let mut out = Vec::new();
        let Some(primary) = set.first() else {
            return out;
        };
        let base = member_base(primary, scope, key);
        // A function is bound under the JS name its module exports.
        let js = match key {
            Some(Key::Value(_, _, js, _)) => Some(js.as_str()),
            _ => None,
        };
        let cx = match class {
            Some(c) => self.class_cx(c, at),
            None => at.cx(),
        };
        // A callable is reported once, by the first of its overloads
        // that has no binding.
        let unbound_first = std::cell::RefCell::new(None);
        let skipped = |m: &Member, why: String| {
            let first = &mut *unbound_first.borrow_mut();
            first.get_or_insert((site(m, class, at), why));
        };
        let said = self.diagnostics.borrow().warnings.len();
        self.site.replace(Some(site(primary, class, at).0));
        // What a variant can't bind is asked of a scope of its own, which
        // declares nothing here.
        let unbound = |v: &Variant<'_>| {
            let apart = Scope::default();
            self.bound(|| self.callable(v, owner, &cx, at, &Naming::new(&apart, js)))
                .err()
        };
        // A method's `_typed` twins follow its plain bindings, and a
        // constructor's its own.
        let mut twins = Vec::new();
        let bind = |twins: &mut Vec<(Reading, &Member)>, out: &mut Vec<Binding>| {
            for (twin, m) in twins.drain(..) {
                let naming = Naming::new(scope, js);
                match self.bound(|| self.callable(&twin.variant(), owner, &cx, at, &naming)) {
                    Ok(fns) => out.extend(fns),
                    Err(why) => skipped(m, why),
                }
            }
        };
        for v in self.variants(set, &base, &cx, at, &unbound, &mut |m, why| skipped(m, why)) {
            let naming = Naming::new(scope, js);
            let (plain, typed) = self.readings(&v, class, &cx, at).unzip();
            let read = plain.as_ref().map(|r| r.variant());
            let read = read.as_ref().unwrap_or(&v);
            match self.bound(|| self.callable(read, owner, &cx, at, &naming)) {
                Ok(fns) => {
                    let set = matches!(v.member.kind, MemberKind::Set(_)) && !fns.is_empty();
                    out.extend(fns);
                    twins.extend(typed.flatten().map(|t| (t, v.member)));
                    if matches!(v.member.kind, MemberKind::New(_)) {
                        bind(&mut twins, &mut out);
                    }
                    if set {
                        let name = naming.name(&v.name);
                        setters.push(Setter { variant: v, name });
                    }
                }
                Err(why) => skipped(v.member, why),
            }
        }
        bind(&mut twins, &mut out);
        self.site.take();
        // A callable with no binding says only why: what stating its
        // types warned of describes nothing.
        if out.is_empty() {
            self.diagnostics.borrow_mut().warnings.truncate(said);
        }
        if let Some(((name, form), reason)) = unbound_first.take() {
            self.skipped(&name, form, &reason, !out.is_empty());
        }
        out
    }

    /// What a value of `c`, written in `cx`, is besides a `c`: every type
    /// an upcast reaches, each once and as `cx` reads it, its type
    /// parameters the arguments it is extended at.
    fn ancestors(&self, c: &Class, loc: &Location, cx: &Context<'_>) -> Ancestors {
        let symbols = &self.symbols;
        let named = |r: &TypeRef, cx: &Context<'_>, subst: &HashMap<&str, Type>| match symbols
            .absolute(&Type::Named(r.clone()), cx, subst)
        {
            Type::Named(r) => Some(r),
            _ => None,
        };
        let none = HashMap::new();
        let own = |parents: &[TypeRef]| -> VecDeque<TypeRef> {
            parents.iter().filter_map(|r| named(r, cx, &none)).collect()
        };
        let mut out = Ancestors::default();
        // It is no ancestor of its own, by an interface that extends it.
        let mut seen = vec![(None, Some(loc.clone()), None)];
        let mut implemented = own(&c.implements);
        // What it extends, nearest first: a class's chain. Then what it
        // and each of them implement, and what those extend in turn.
        for chain in [true, false] {
            let mut queue = match chain {
                true => own(&c.extends),
                false => std::mem::take(&mut implemented),
            };
            let mut own = queue.len();
            while let Some(r) = queue.pop_front() {
                // An alias of what names no declaration is listed as it
                // is written, and extends nothing.
                let head = match symbols.head(&Type::Named(r.clone()), cx) {
                    Type::Named(head) => head,
                    _ => r.clone(),
                };
                let found = symbols.resolve_decl(&head.path, cx);
                let key = match &found {
                    Some((loc, _)) => (symbols.lib_of(&head.path, cx), Some(loc.clone()), None),
                    None => (None, None, Some(r.path.clone())),
                };
                let listed = !seen.contains(&key);
                if chain && own > 0 {
                    own -= 1;
                    out.direct += usize::from(listed);
                }
                if !listed {
                    continue;
                }
                seen.push(key);
                match chain {
                    true => out.chain.push(r),
                    false => out.implemented.push(r),
                }
                let (Some((_, TypeDecl::Class(p))), Some(inside)) =
                    (found, symbols.inside(&head.path, cx))
                else {
                    continue;
                };
                let pcx = inside.with_class(p);
                let mut subst: HashMap<&str, Type> = HashMap::new();
                for (i, tp) in p.tparams.iter().enumerate() {
                    let t = match (head.args.get(i), &tp.default) {
                        (Some(t), _) => t.clone(),
                        (None, Some(d)) => symbols.absolute(d, &pcx, &subst),
                        (None, None) => Type::Any,
                    };
                    subst.insert(tp.name.as_str(), t);
                }
                queue.extend(p.extends.iter().filter_map(|r| named(r, &pcx, &subst)));
                let implements = p.implements.iter().filter_map(|r| named(r, &pcx, &subst));
                match chain {
                    true => implemented.extend(implements),
                    false => queue.extend(implements),
                }
            }
        }
        out
    }

    /// A class or interface: its type and the members held with it.
    fn class(&self, c: &'a Class, at: &At<'a>, held: Held) -> TokenStream {
        let loc = at.loc(&c.name);
        let id = self.type_ident(&loc);
        let js = self.js_name(&loc);
        let cx = self.class_cx(c, at);
        let family = self.family(&loc);
        let params = c.tparams.iter().map(|p| cased(Kind::Type, &p.name));
        let path = match c.tparams.is_empty() {
            true => quote! { #id },
            false => quote! { #id<#(#params),*> },
        };
        let (instance, deref) = self.family_parent(c, &path, &cx, at).unzip();
        // A parent is extended once, however many of them it is, and so
        // is the one Rust type two of them are, at the first's arguments.
        let mut attrs: Vec<TokenStream> = Vec::new();
        let head = |t: &TokenStream| {
            t.to_string()
                .split('<')
                .next()
                .map(|h| h.trim().to_string())
        };
        let extend = |attrs: &mut Vec<TokenStream>, p: TokenStream| {
            let attr = quote! { extends = #p };
            if !attrs.iter().any(|a| head(a) == head(&attr)) {
                attrs.push(attr);
            }
        };
        if let Some(instance) = &instance {
            extend(&mut attrs, quote! { Object });
            extend(&mut attrs, instance.clone());
        }
        // The first is the type's `Deref`, which wasm-bindgen builds at
        // the parent's defaults, so it is named bare. Each after it is
        // an upcast, at its arguments.
        let parent = |attrs: &mut Vec<TokenStream>, parent: &TypeRef, stated: bool| {
            let bare = attrs.is_empty();
            let named = |args: &[Type]| {
                let t = Type::Named(TypeRef {
                    path: parent.path.clone(),
                    args: args.to_vec(),
                });
                // One no crate declares that the type doesn't name itself
                // is nothing to map: it is left out without a word.
                self.bound(|| match self.ty(&t, &cx, at, Pos::Ret)? {
                    p if !stated && self.is_unresolved(&p) => Err(crate::types::Unbound::new()),
                    p => Ok(p),
                })
            };
            let args = Some(&parent.args[..]).filter(|args| !bare && !args.is_empty());
            match args
                .and_then(|args| named(args).ok())
                .map_or_else(|| named(&[]), Ok)
            {
                // A parent no crate declares is the `JsValue` every type
                // is already.
                Ok(p) if self.is_unresolved(&p) => {}
                Ok(p) => extend(attrs, p),
                Err(why) if why.is_empty() => {}
                Err(why) => self.not_bound(&format!("{} extends", c.name), &why),
            }
        };
        let ancestors = self.ancestors(c, &loc, &cx);
        for (i, p) in ancestors.chain.iter().enumerate() {
            // With no parent of its own to extend the `Deref` is
            // `Object`: an ancestor beyond them, as an interface a class
            // implements, is an upcast alone.
            if i == ancestors.direct && attrs.is_empty() {
                extend(&mut attrs, quote! { Object });
            }
            match (i, &instance) {
                (0, Some(_)) => {}
                _ => parent(&mut attrs, p, i < ancestors.direct),
            }
        }
        if attrs.is_empty() && !ancestors.implemented.is_empty() {
            extend(&mut attrs, quote! { Object });
        }
        for p in &ancestors.implemented {
            parent(&mut attrs, p, false);
        }
        extend(&mut attrs, quote! { Object });
        attrs.extend(instance.map(|_| quote! { no_deref }));
        // An interface names no JS class: a value is one by the test its
        // `instance` states, and any object is one that has none.
        // Its constructor and statics are still of the JS value named
        // as it, which `js_class` binds.
        let shape = c.kind == ClassKind::Interface;
        let renamed = needs_js_name(&id, &js);
        attrs.extend((renamed && !shape).then(|| quote! { js_name = #js }));
        if !shape {
            attrs.extend(js_namespace_attr(&self.js_namespace(at)));
        }
        match self.type_test(&loc, at) {
            Some(test) => attrs.push(quote! { is_type_of = #test }),
            None if shape => attrs.push(quote! { is_type_of = JsValue::is_object }),
            None => {}
        }
        let owner = Owner::Type {
            ident: &id,
            path: &path,
            tparams: &c.tparams,
            loc: &loc,
            js_class: renamed.then_some(js.as_str()),
            private: false,
        };
        // A parent beyond the first is reached through `AsRef` alone, so
        // its members are declared here, before the type's own.
        let inherited = self.inherited(c, &cx);
        let kept = |m: &&Member| held.keeps(m) && !is_object_new(m);
        // A constant is no member of the extern block.
        let constant = |m: &&Member| matches!(m.kind, MemberKind::Const(..));
        let (constants, own): (Vec<&Member>, Vec<&Member>) =
            c.members.iter().filter(kept).partition(constant);
        let own: Vec<&Member> = own.into_iter().map(|m| inherited.own(m)).collect();
        let beyond = inherited.beyond.iter().filter(|m| !redeclared(&own, m));
        let declared: Vec<&Member> = beyond.chain(own.iter().copied()).collect();
        // A constructor running another JS value stands outside the type.
        let elsewhere = |e: &JsEntry| matches!(e, JsEntry::New(_));
        let constructs = |m: &Member| {
            matches!(m.kind, MemberKind::New(_)) && !m.meta.attrs.js.iter().any(elsewhere)
        };
        let generated: &[&str] = match c.members.iter().any(constructs) {
            true if c.members.iter().any(is_object_new) => &["new", "builder", "build"],
            true => &["new"],
            false => &[],
        };
        let reached = inherited.first.iter().filter(|m| !redeclared(&own, m));
        let scope = Scope::of_members(declared.iter().copied(), reached, generated);
        let names = scope.constants(&constants);
        let constants = constants.iter().zip(&names);
        let constants = constants.map(|(m, name)| self.constant(m, name, Some(c), at));
        let constants: Vec<TokenStream> = constants.filter(|c| !c.is_empty()).collect();
        // Of the bare type, which is the generic one at its defaults, so
        // that `Type::NAME` names it as it does a static function.
        let constants = (!constants.is_empty()).then(|| quote! { impl #id { #(#constants)* } });
        let mut setters = Vec::new();
        let bounded = c.tparams.iter().map(|p| {
            let abi = match self.options.experimental_generic_mono {
                true => quote! {},
                false => quote! { ::wasm_bindgen::JsGeneric },
            };
            Family::declared(family, p, abi)
        });
        let bounded: Vec<TokenStream> = bounded.collect();
        let (iterator, iterable) = self.iterable(c, &path, &bounded, at).unzip();
        let mut iterator = iterator.flatten().map(Binding::import);
        let bindings: Vec<Binding> = overloads(declared.iter().copied())
            .iter()
            .flat_map(|set| {
                let key = Key::member(set[0]);
                let private = iterator.take_if(|_| crate::sequences::is_iterator(set[0]));
                let members =
                    self.members(set, &owner, Some(c), at, &scope, key.as_ref(), &mut setters);
                private.into_iter().chain(members)
            })
            .collect();
        let factories = self.dictionary(c, at, &owner, (&inherited, &declared), &scope, setters);
        let (members, wrappers): (Vec<_>, Vec<_>) =
            bindings.into_iter().map(|b| (b.import, b.wrapper)).unzip();
        let mut wrapped: Vec<_> = wrappers.into_iter().flatten().collect();
        let bounded = quote! { <#(#bounded),*> };
        let wrappers = crate::wrappers::impls(&wrapped, &id, &path, &bounded);
        let display = scope.display().map(|(doc, caller)| {
            let caller = ident(&caller);
            let generics = (!c.tparams.is_empty()).then_some(&bounded);
            quote! {
                #doc
                impl #generics core::fmt::Display for #path {
                    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
                        f.write_str(&self.#caller().map_err(|_| core::fmt::Error)?)
                    }
                }
            }
        });
        let tparams = match self.declared_tparams(&c.tparams, family, &cx, at) {
            Ok(tparams) => tparams,
            Err(why) => {
                self.not_bound(&c.name, &why);
                return quote! {};
            }
        };
        self.keyed.keep(&mut wrapped);
        let doc = crate::callables::doc(&c.meta.doc);
        // A blank line between the doc and its deprecation note.
        let gap = (c.meta.doc.is_some() && c.meta.attrs.deprecated.is_some())
            .then(|| quote! { #[doc = ""] });
        let deprecated = crate::callables::deprecated_doc(&c.meta);
        let block = self.extern_block(
            at,
            quote! {
                #doc
                #gap
                #deprecated
                #[wasm_bindgen(#(#attrs),*)]
                #[derive(Debug, Clone, PartialEq, Eq)]
                pub type #id #tparams;
                #(#members)*
            },
        );
        let reexport = self
            .reexported(&loc)
            .map(|name| quote! { pub use #id as #name; });
        let aliases = self.names.aliases(&loc).iter().map(|alias| {
            let alias = ident(alias);
            quote! {
                #[allow(dead_code)]
                pub type #alias = #id;
            }
        });
        let traits = self.family_traits(&loc, &cx, at);
        quote! { #block #constants #deref #iterable #wrappers #factories #traits #display #reexport #(#aliases)* }
    }
}

#[cfg(test)]
mod tests {
    use crate::{rust, warnings, GenerateOptions};

    /// An interface names no JS class as a type, but its constructor
    /// and statics are of the JS value named as it.
    #[test]
    fn an_interfaces_constructor_and_statics_bind_its_js_name() {
        let ir = "ir 1;\ninterface DOMThing { new(); static supports(s: str): bool; get size(): f64; }\n\
                  namespace ns { interface XMLThing { static make(): XMLThing; } }";
        let out = rust(ir, &GenerateOptions::new());
        for item in [
            "# [wasm_bindgen (extends = Object , is_type_of = JsValue :: is_object)]\n    #[derive(Debug, Clone, PartialEq, Eq)]\n    pub type DomThing;",
            "#[wasm_bindgen(constructor, js_class = \"DOMThing\")]\n    pub fn new() -> DomThing;",
            "# [wasm_bindgen (static_method_of = DomThing , js_class = \"DOMThing\")]\n    pub fn supports(s: &str) -> bool;",
            "#[wasm_bindgen(method, getter)]\n    pub fn size(this: &DomThing) -> f64;",
            "# [wasm_bindgen (static_method_of = XmlThing , js_class = \"XMLThing\" , js_namespace = \"ns\")]\n        pub fn make() -> XmlThing;",
        ] {
            assert!(out.contains(item), "no `{item}` in:\n{out}");
        }
    }

    /// The `extends` of the type `name` in `out`, in order.
    fn extends(out: &str, name: &str) -> Vec<String> {
        let named = [";", "<"].map(|end| out.find(&format!("pub type {name}{end}")));
        let at = named.into_iter().flatten().min().expect(name);
        let attr = out[..at].rfind("wasm_bindgen").unwrap();
        let attr: String = out[attr..at].split_whitespace().collect();
        let listed = attr.split("extends=").skip(1);
        listed
            .map(|p| p.trim_end_matches([',', ')', ']']).to_string())
            .map(|p| p.split(",is_type_of").next().unwrap().to_string())
            .map(|p| p.split(")]#[").next().unwrap().to_string())
            .collect()
    }

    #[test]
    fn a_class_lists_each_ancestor_nearest_first_then_what_they_implement() {
        let ir = "ir 1;
            interface Base { get b(): str; }
            interface Mixin extends Base { get m(): str; }
            interface Other { get o(): str; }
            class A implements Other { get o(): str; }
            class B extends A implements Mixin { get m(): str; get b(): str; }
            class C extends B implements Other {}
            class D implements Mixin { get m(): str; get b(): str; }";
        let out = rust(ir, &GenerateOptions::new());
        assert_eq!(
            extends(&out, "B"),
            ["A", "Mixin", "Other", "Base", "Object"]
        );
        assert_eq!(
            extends(&out, "C"),
            ["B", "A", "Other", "Mixin", "Base", "Object"]
        );
        // With no class the deref is `Object`.
        assert_eq!(extends(&out, "D"), ["Object", "Mixin", "Base"]);
        assert_eq!(extends(&out, "Mixin"), ["Base", "Object"]);
        assert_eq!(warnings(ir, &GenerateOptions::new()), "");
    }

    #[test]
    fn an_ancestor_after_the_first_is_at_its_arguments() {
        let ir = "ir 1;
            class Item {}
            class Bag<K, V> { get(key: K): V; }
            class Items<V> extends Bag<Str, V> {}
            class Named extends Items<Item> {}
            interface Pair<A, B = A> { get a(): A; get b(): B; }
            interface Twin extends Pair<F64> {}
            interface Both extends Item, Twin {}";
        let out = rust(ir, &GenerateOptions::new());
        // The first is the `Deref`, bare.
        assert_eq!(extends(&out, "Items"), ["Bag", "Object"]);
        assert_eq!(
            extends(&out, "Named"),
            ["Items", "Bag<JsString,Item>", "Object"]
        );
        assert_eq!(
            extends(&out, "Both"),
            ["Item", "Twin", "Pair<Number>", "Object"]
        );
    }

    #[test]
    fn a_libs_ancestors_are_listed_and_a_chain_ends_where_the_ir_states_no_parent() {
        let ir = "ir 1;\nwith std;
            class Fault extends Error {}
            class Denied extends Fault {}
            class Foreign {}
            class Mine extends Foreign {}
            class Sub extends Mine {}";
        let ir = ts_gen_abi::text::parse(ir).unwrap();
        let external = |map: &mut crate::ExternalMap| map.add_mapping("Foreign=::other::Foreign");
        let (out, _) =
            crate::generate_from_ir(ir, None, external, &GenerateOptions::new()).unwrap();
        assert_eq!(extends(&out, "Denied"), ["Fault", "Error", "Object"]);
        assert_eq!(extends(&out, "Sub"), ["Mine", "Foreign", "Object"]);
        assert!(out.contains("use ::other::Foreign"), "{out}");
    }

    #[test]
    fn a_type_is_no_ancestor_of_itself() {
        let ir = "ir 1;
            interface Mix extends A { mix(); }
            class A implements Mix { mix(); }";
        let out = rust(ir, &GenerateOptions::new());
        assert_eq!(extends(&out, "A"), ["Object", "Mix"]);
        assert_eq!(extends(&out, "Mix"), ["A", "Object"]);
    }

    #[test]
    fn an_ancestor_no_crate_declares_is_no_error() {
        // `IteratorObject` extends `Disposable`, which `js_sys` lacks:
        // nothing the input names.
        let ir = "ir 1;\nwith std;
            interface Entries extends IteratorObject<str> {}";
        let ir = ts_gen_abi::text::parse(ir).unwrap();
        let (out, diagnostics) =
            crate::generate_from_ir(ir, None, |_| {}, &GenerateOptions::new()).unwrap();
        // It is `js_sys::Iterator`, as the `Iterator` it extends is.
        assert_eq!(extends(&out, "Entries"), ["Iterator", "Object"]);
        assert!(diagnostics.errors.is_empty(), "{:?}", diagnostics.errors);
        assert!(!out.contains("Disposable"), "{out}");
    }

    #[test]
    fn an_export_is_not_imported() {
        let ir = "ir 1;\nexport run(a: Unit): str;\nexport run(a: f64): str;\nstop();";
        let out = rust(ir, &GenerateOptions::new());
        assert!(!out.contains("fn run"), "{out}");
        assert!(out.contains("pub fn stop();"), "{out}");
        assert_eq!(warnings(ir, &GenerateOptions::new()), "");
    }

    #[test]
    fn a_warning_names_a_member_by_its_path_and_an_accessor_by_its_form() {
        let ir = "ir 1;\nclass C {\n  new(a: Unit);\n  get g(): Unit;\n  set s(v: Unit);\n  static get h(): Unit;\n  static set t(v: Unit);\n  @js(name = \"js\") m(a: Unit);\n}\nnamespace ns { f(a: Unit); get v(): Unit; }";
        let said = warnings(ir, &GenerateOptions::new());
        for of in [
            "`C.C`:",
            "`C.g` (Get):",
            "`C.s` (Set):",
            "`C.h` (StaticGet):",
            "`C.t` (StaticSet):",
            "`C.js`:",
            "`ns.f`:",
            "`ns.v` (Variable):",
        ] {
            let line = format!("{of} no binding for the type `Unit`; skipped");
            assert!(said.contains(&line), "no `{line}` in:\n{said}");
        }
        let ir = "ir 1;\nmodule \"m\" { class C { m(a: Unit); } export { C }; }";
        let options = GenerateOptions::new().roots(vec![crate::Root::Module("m".into())]);
        let said = warnings(ir, &options);
        assert_eq!(said, "`m:C.m`: no binding for the type `Unit`; skipped");
    }

    #[test]
    fn a_warning_names_a_symbol_keyed_member_by_its_key() {
        let ir = "ir 1;\nclass C { @js(symbol = iterator) m(): Unit; }";
        let said = warnings(ir, &GenerateOptions::new());
        let skipped = "`C.[Symbol.iterator]`: no binding for the type `Unit`; skipped";
        assert_eq!(said, skipped);
    }

    #[test]
    fn the_binding_limit_names_the_member_by_its_path() {
        let ir = "ir 1;\nenum E { A(str); B(f64); C(bool); }\nnamespace ns { class C { m(a: .E, b: .E, c: .E, d: .E); } }";
        let out = crate::rust(ir, &GenerateOptions::new());
        let whole = "pub fn m(this: &C, a: &super::E, b: &super::E, c: &super::E, d: &super::E);";
        assert!(out.contains(whole) && !out.contains("fn m_with"), "{out}");
        let said = warnings(ir, &GenerateOptions::new());
        let limit = "`ns.C.m`: its parameters' arms expand to 81 bindings (above the 64-binding limit), so each enum is taken whole";
        assert!(said.contains(limit), "{said}");
    }

    #[test]
    fn a_member_with_no_binding_is_skipped_for_its_reason() {
        let ir = "ir 1;\ninterface P { @js(object = { code = 200 }) new200(); get code(): f64; }";
        let said = warnings(ir, &GenerateOptions::new());
        assert_eq!(said, "`P.new200`: no binding for `@js(object)`; skipped");
    }

    #[test]
    fn a_member_with_no_binding_declares_no_enum() {
        let ir = "ir 1;\nenum E { A(str, f64); }\ninterface I { m(): buffer throws E; }";
        let options = GenerateOptions {
            experimental_generic_mono: true,
            ..GenerateOptions::new()
        };
        let out = crate::rust(ir, &options);
        assert!(!out.contains("pub enum"), "{out}");
    }

    #[test]
    fn a_callable_is_reported_once_by_its_first_overload_without_a_binding() {
        let ir = "ir 1;\nf(a: Unit);\nf(a: Vec<u8>);\ng(a: f64);\ng(a: Unit);\ng(a: Vec<u8>);";
        let said = warnings(ir, &GenerateOptions::new());
        let lines = [
            "`f`: no binding for the type `Unit`; skipped",
            "`g`: no binding for the type `Unit`; overload skipped",
        ];
        assert_eq!(said, lines.join("\n"));
    }

    #[test]
    fn a_variable_nothing_reads_is_written_all_the_same() {
        let ir = "ir 1;\nset lone(v: str);\nget both(): str;\nset both(v: str);\nnamespace ns { set inner(v: Unit); }\nmodule \"m\" { get kept(): f64; set kept(v: f64); namespace n { set held(v: f64); } export { kept, n }; }";
        let options = GenerateOptions::new().roots(vec![crate::Root::Ir]);
        let said = warnings(ir, &options);
        let lines = [
            "`ns.inner` (Variable): no binding for the type `Unit`; skipped",
            "`m:kept` (Variable): no binding for the setter of a module's export, which only the module assigns; skipped",
        ];
        assert_eq!(said, lines.join("\n"));
        let out = rust(ir, &options);
        for item in [
            "pub fn set_lone(val: &str);",
            "pub fn both() -> String;",
            "pub fn set_both(val: &str);",
            "pub fn kept() -> f64;",
            "#[wasm_bindgen(js_namespace = \"n\", setter)]\n            pub fn set_held(val: f64);",
        ] {
            assert!(out.contains(item), "no `{item}` in:\n{out}");
        }
        assert!(!out.contains("set_kept") && !out.contains("inner"), "{out}");
    }

    /// Whether `out` has `item`, however each is laid out.
    #[track_caller]
    fn has(out: &str, item: &str) {
        let flat = |s: &str| s.split_whitespace().collect::<Vec<_>>().join(" ");
        assert!(flat(out).contains(&flat(item)), "no `{item}` in:\n{out}");
    }

    fn mono() -> GenerateOptions {
        GenerateOptions::new()
            .experimental_generic_mono(true)
            .fallible(true)
    }

    const CONSTANTS: &str = "ir 1;\nclass Node {\n  /// An element.\n  static const ELEMENT_NODE: u16 = 1;\n  static make(): Node;\n  static const TIMEOUT_IGNORED: f64 = -1;\n}\n\
        interface Shape { static const SIDES: u8 = 4; get width(): f64; }\n\
        namespace GPUBufferUsage {\n  /// Mapped to read.\n  const MAP_READ: u32 = 1;\n  run();\n}\n\
        /// The version.\nconst VERSION: f64 = 3;\ntake(s: Shape);";

    #[test]
    fn a_constant_is_a_pub_const_where_its_containers_statics_are() {
        for options in [GenerateOptions::new(), mono()] {
            let out = rust(CONSTANTS, &options);
            has(
                &out,
                "impl Node { #[doc = \" An element.\"] pub const ELEMENT_NODE: u16 = 1; pub const TIMEOUT_IGNORED: f64 = -1.0; }",
            );
            has(&out, "impl Shape { pub const SIDES: u8 = 4; }");
            has(
                &out,
                "pub mod gpu_buffer_usage { #[allow(unused_imports)] use super::*; #[doc = \" Mapped to read.\"] pub const MAP_READ: u32 = 1;",
            );
            has(
                &out,
                "#[doc = \" The version.\"] pub const VERSION: f64 = 3.0;",
            );
            assert_eq!(warnings(CONSTANTS, &options), "");
        }
    }

    #[test]
    fn a_constant_has_no_import() {
        let out = rust(CONSTANTS, &GenerateOptions::new());
        for name in [
            "ELEMENT_NODE",
            "TIMEOUT_IGNORED",
            "SIDES",
            "MAP_READ",
            "VERSION",
        ] {
            assert_eq!(out.matches(name).count(), 1, "{name} in:\n{out}");
            let snake = name.to_lowercase();
            let imported = [format!("fn {snake}"), format!("static {snake}")];
            assert!(
                !imported.iter().any(|i| out.contains(i)),
                "{snake} in:\n{out}"
            );
        }
        let block = "#[wasm_bindgen]\nextern \"C\" {\n    # [wasm_bindgen (extends = Object)]\n    #[derive(Debug, Clone, PartialEq, Eq)]\n    pub type Node;\n    # [wasm_bindgen (static_method_of = Node)]\n    pub fn make() -> Node;\n}\nimpl Node {";
        assert!(out.contains(block), "{out}");
    }

    #[test]
    fn a_constant_of_a_module_is_under_each_name_it_is_exported_by() {
        let ir = "ir 1;\nmodule \"m\" {\n  const LEVEL: f64 = 0.5;\n  export { LEVEL, LEVEL as depth };\n}\nconst GLOBAL: u8 = 2;";
        let options = GenerateOptions::new().roots(vec![crate::Root::Module("m".into())]);
        let out = rust(ir, &options);
        has(
            &out,
            "pub mod m { #[allow(unused_imports)] use super::*; pub const LEVEL: f64 = 0.5; pub const DEPTH: f64 = 0.5; }",
        );
        assert!(!out.contains("GLOBAL"), "{out}");
    }

    #[test]
    fn a_constant_is_held_as_a_static_getter_is() {
        let ir = "ir 1;\nclass Node { static const A: u8 = 1; static get a(): u8; }\n\
            class User { static const B: u8 = 2; get node(): Node; }\n\
            const C: u8 = 3;\nconst D: u8 = 4;\nnamespace ns { const E: u8 = 5; }";
        let root = |name: &str| crate::Root::Decl(ts_gen_abi::ir::Path::rooted([name]));
        let out = rust(
            ir,
            &GenerateOptions::new().roots(vec![root("User"), root("C")]),
        );
        has(&out, "pub type Node;");
        has(&out, "impl User { pub const B: u8 = 2; }");
        has(&out, "pub const C: u8 = 3;");
        for dropped in ["A:", "fn a()", "D:", "E:"] {
            assert!(!out.contains(dropped), "`{dropped}` in:\n{out}");
        }
    }

    #[test]
    fn a_constant_of_a_generic_class_is_of_the_bare_type() {
        let ir = "ir 1;\nclass Holder<T> { static const LIMIT: u32 = 7; static count(): f64; get value(): T; }";
        for options in [GenerateOptions::new(), mono()] {
            let out = rust(ir, &options);
            has(&out, "impl Holder { pub const LIMIT: u32 = 7; }");
        }
    }

    #[test]
    fn a_redeclared_constant_is_emitted_once() {
        let ir =
            "ir 1;\nnamespace N { const LIMIT: u8 = 1; }\nnamespace N { const LIMIT: u8 = 1; }";
        let out = rust(ir, &GenerateOptions::new());
        assert_eq!(out.matches("pub const LIMIT").count(), 1, "{out}");
    }

    #[test]
    fn a_constant_that_is_no_number_of_its_type_is_skipped() {
        let ir = "ir 1;\nclass C { static const A: str = 1; static const B: u8 = 0.5; static const D: bool = 1; }\nnamespace ns { const E: i8 = 128; }";
        let out = rust(ir, &GenerateOptions::new());
        assert!(!out.contains("const"), "{out}");
        let said = warnings(ir, &GenerateOptions::new());
        let lines = ["C.A", "C.B", "C.D", "ns.E"].map(|of| {
            format!("`{of}`: no binding for a constant that is no number of a number type; skipped")
        });
        assert_eq!(said, lines.join("\n"));
    }

    #[test]
    fn a_member_with_no_binding_leaves_its_skip_as_its_only_warning() {
        let said = crate::warnings(
            "ir 1;\nf(p: arr<buffer>, r: Unit);\ng(p: arr<buffer>): Unit;",
            &GenerateOptions::new(),
        );
        assert_eq!(
            said,
            "`f`: no binding for the type `Unit`; skipped\n`g`: no binding for the type `Unit`; skipped"
        );
    }
}
