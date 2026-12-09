//! Type aliases: the item each declares, the type a reference to one
//! reads as, and the names they give the enums of their unions.
//!
//! An alias of literals alone is an enum under its own name. An alias of
//! a union of value arms (strings, numbers, classes) is an enum an
//! argument takes whole, converting from each arm. Any other alias is a
//! Rust alias of its type, which a reference reads through.

use std::collections::HashSet;
use std::rc::Rc;

use proc_macro2::{TokenStream, TokenTree};
use quote::quote;
use ts_gen_abi::ir::{Alias, Bound, Decl, Literal, Scalar, Type, TypeParam, TypeRef};
use ts_gen_abi::resolve::{Context, Location, Symbols, TypeDecl};

use crate::names::{ident, At};
use crate::overloads::{Arm, Given};
use crate::types::{handle, Pos, Unbound};
use crate::unions::{integers, spelled, Arms, Reading, Variant};
use crate::Gen;

/// The views of a buffer an argument enum converts from.
const VIEWS: &[&str] = &[
    "Int8Array",
    "Uint8Array",
    "Uint8ClampedArray",
    "Int16Array",
    "Uint16Array",
    "Int32Array",
    "Uint32Array",
    "Float32Array",
    "Float64Array",
    "BigInt64Array",
    "BigUint64Array",
    "DataView",
];

/// What an alias the output declares is.
#[derive(Clone)]
pub(crate) enum Kind {
    /// A union of literals alone: an enum under the alias's name.
    Literals(Rc<Arms>),
    /// A union of value arms: an enum an argument takes whole.
    Whole(Rc<Whole>),
    /// One that reaches itself: named where it is used, not read through.
    Recursive,
    /// Any other: a reference reads as its type.
    Plain,
}

/// The enum of a union alias an argument takes whole.
pub(crate) struct Whole {
    pub arms: Arms,
    /// Whether a read of the alias is the enum too: it tells the arms
    /// apart as it would the union written out.
    pub readable: bool,
    /// Whether the alias admits an empty beside its arms.
    pub empties: bool,
    /// Whether its arms share no type a list given could hold instead.
    pub erased: bool,
    /// The Rust module declaring it; none for an instance of a generic
    /// alias, whose enum stands at the end of the output.
    pub module: Option<Vec<String>>,
    /// The enum's name: the alias's, and `<Alias>Kind` under mono, where
    /// the alias's name is the trait an argument takes.
    pub name: String,
    /// The alias's name.
    pub alias: String,
}

/// The alias at `loc` as a type, from any context.
fn alias_type(loc: &Location) -> Type {
    Type::Named(TypeRef {
        path: loc.absolute(),
        args: Vec::new(),
    })
}

impl<'a> Gen<'a> {
    /// The Rust module of the declaration at `loc`.
    fn module_of(&self, loc: &Location) -> Vec<String> {
        self.rust_mod(loc.module.as_deref(), &loc.path[..loc.path.len() - 1])
    }

    /// What the alias `a`, which the IR declares at `loc`, is.
    pub(crate) fn alias_kind(&self, loc: &Location, a: &Alias) -> Kind {
        if let Some(kind) = self.unions.borrow().aliases.get(loc) {
            return kind.clone();
        }
        // One with an arm the generator doesn't bind reads through.
        let kind = self.classify(loc, a).unwrap_or(Kind::Plain);
        let mut table = self.unions.borrow_mut();
        table.aliases.insert(loc.clone(), kind.clone());
        kind
    }

    fn classify(&self, loc: &Location, a: &Alias) -> Result<Kind, Unbound> {
        if self.symbols.recursive(loc) {
            return Ok(Kind::Recursive);
        }
        let (t, cx) = (alias_type(loc), Context::default());
        // A `buffer` is the union of a buffer and a view of one.
        let buffer = self.symbols.head(&t, &cx) == Type::Buffer;
        if !a.tparams.is_empty() || !(buffer || self.is_union(&t, &cx)) {
            return Ok(Kind::Plain);
        }
        let (_, undefined, null) = self.symbols.empties(&t, &cx);
        let (written, flat) = match buffer {
            true => (vec![Type::Buffer], vec![Type::Buffer]),
            false => (self.written(&t, &cx), self.flat(&t, &cx)),
        };
        let literal = |a: &Type| matches!(a, Type::Lit(_));
        if written.iter().all(literal) {
            let string = |a: &Type| matches!(a, Type::Lit(Literal::Str(_)));
            // An alias of an alias of literals names the first's enum.
            let own = matches!(a.ty, Type::Union(_)) && !undefined && !null;
            let arms = match own && flat.len() > 1 && (flat.iter().all(string) || integers(&flat)) {
                true => self.enum_arms(&flat, &flat, &At::default())?,
                false => None,
            };
            return Ok(arms.map_or(Kind::Plain, |arms| Kind::Literals(Rc::new(arms))));
        }
        if !self.taken_whole(&written, &flat) {
            return Ok(Kind::Plain);
        }
        let alias = self.type_ident(loc).to_string();
        // A name is numbered against those of its own JS module alone.
        let apart = loc.module.is_some() && loc.path.len() == 1;
        let name = match (self.options.experimental_generic_mono, apart) {
            (true, false) => self.unions.borrow_mut().declare(&format!("{alias}Kind")),
            (true, true) => format!("{alias}Kind"),
            (false, _) => alias.clone(),
        };
        // Its payloads are named from where the alias declares it.
        let at = At {
            module: loc.module.as_deref(),
            ns: loc.path[..loc.path.len() - 1]
                .iter()
                .map(String::as_str)
                .collect(),
        };
        let module = Some(self.module_of(loc));
        let whole = self.whole(&t, &cx, &flat, (module, &at), name, alias)?;
        Ok(Kind::Whole(Rc::new(whole)))
    }

    /// The argument enum of the union `t`, whose arms `flat` are value
    /// arms: the enum a read of it takes, where that tells each arm
    /// apart, else one of the arms as written.
    fn whole(
        &self,
        t: &Type,
        cx: &Context<'_>,
        flat: &[Type],
        (module, at): (Option<Vec<String>>, &At<'_>),
        name: String,
        alias: String,
    ) -> Result<Whole, Unbound> {
        let (_, undefined, null) = self.symbols.empties(t, cx);
        let read = self.read_arms_at(t, cx, at)?.filter(|arms| arms.exact);
        let readable = read.is_some();
        let arms = match read {
            Some(arms) => arms,
            None => self.argument_arms(flat, at)?,
        };
        Ok(Whole {
            arms,
            readable,
            empties: undefined || null,
            erased: matches!(self.shared(flat, cx), Reading::Erased),
            module,
            name,
            alias,
        })
    }

    /// The argument enum of `r`, an instance of a generic alias whose
    /// arms are value arms: named for the alias and its arguments, and
    /// declared at the end of the output where it is first named.
    fn instance(&self, r: &TypeRef, cx: &Context<'_>) -> Option<Rc<Whole>> {
        let (loc, TypeDecl::Alias(a)) = self.symbols.resolve_decl(&r.path, cx)? else {
            return None;
        };
        let t = Type::Named(r.clone());
        let generic = r.args.iter().any(|a| self.names_type_param(a, cx));
        let local = self.symbols.lib_of(&r.path, cx).is_none();
        if r.args.is_empty() || generic || !local || !self.is_union(&t, cx) {
            return None;
        }
        let Kind::Plain = self.alias_kind(&loc, a) else {
            return None;
        };
        let flat = self.flat(&t, cx);
        if !self.taken_whole(&self.written(&t, cx), &flat) {
            return None;
        }
        let args = r.args.iter().map(|a| {
            let a = self.symbols.absolute(a, cx, &Default::default());
            spelled(&[&a])
        });
        let name: String = [a.name.clone()].into_iter().chain(args).collect();
        if let Some(whole) = self.unions.borrow().instances.get(&name) {
            return Some(whole.clone());
        }
        let (alias, kind) = {
            let mut table = self.unions.borrow_mut();
            let alias = table.declare(&name);
            let kind = match self.options.experimental_generic_mono {
                true => table.declare(&format!("{name}Kind")),
                false => alias.clone(),
            };
            (alias, kind)
        };
        let whole = Rc::new(
            self.whole(&t, cx, &flat, (None, &At::default()), kind, alias)
                .ok()?,
        );
        let item = self.whole_item(&whole);
        let mut table = self.unions.borrow_mut();
        let key = match whole.readable && table.named(&whole.arms.key).is_none() {
            true => whole.arms.key.clone(),
            false => format!("instance {name}"),
        };
        table.name(&key, whole.name.clone(), Vec::new(), Some(item));
        table.instances.insert(name, whole.clone());
        Some(whole)
    }

    /// Whether the arms `flat`, `written` through their aliases, are
    /// those of an argument enum: two to nine, each a value arm.
    fn taken_whole(&self, written: &[Type], flat: &[Type]) -> bool {
        let arms = flat.len() + usize::from(flat.contains(&Type::Buffer));
        let literal = written.iter().any(|a| matches!(a, Type::Lit(_)));
        !literal && (2..=9).contains(&arms) && flat.iter().all(|a| self.is_value_arm(a))
    }

    /// Whether `t` is an arm an argument enum holds: a string, a number,
    /// a boolean, a `bigint`, a buffer, or a class or interface without
    /// type parameters.
    fn is_value_arm(&self, t: &Type) -> bool {
        match t {
            Type::Str | Type::BigInt | Type::Buffer => true,
            Type::Scalar(Scalar::F64 | Scalar::Bool) => true,
            Type::Named(r) if r.args.is_empty() => {
                let decl = self.symbols.resolve_decl(&r.path, &Context::default());
                matches!(decl, Some((_, TypeDecl::Class(c))) if c.tparams.is_empty())
            }
            _ => false,
        }
    }

    /// The aliases the output declares among `items` and the containers
    /// inside them, an outer container's before an inner one's. The name
    /// of each type it declares is taken on the way.
    fn aliases_of(&self, items: &'a [Decl], at: &At<'a>, out: &mut Vec<(Location, &'a Alias)>) {
        for d in items {
            let (Decl::Class(_) | Decl::Enum(_) | Decl::Alias(_)) = d else {
                continue;
            };
            let loc = at.loc(d.name().unwrap_or_default());
            if self.surface.ty(&loc).is_none() {
                continue;
            }
            // A type's name anywhere is no enum's, but for an alias in a
            // module, which may name the enum of its union.
            if loc.path.len() == 1 && loc.module.is_none() || !matches!(d, Decl::Alias(_)) {
                let name = self.type_ident(&loc).to_string();
                self.unions.borrow_mut().reserve(name);
            }
            if let Decl::Alias(a) = d {
                out.push((loc, a));
            }
        }
        for d in items {
            match d {
                Decl::Namespace(n) => self.aliases_of(&n.items, &at.inside(&n.name), out),
                Decl::Module(m) => {
                    let inner = At {
                        module: Some(&m.spec),
                        ns: Vec::new(),
                    };
                    self.aliases_of(&m.items, &inner, out)
                }
                _ => {}
            }
        }
    }

    /// Names the enums the aliases of `items` declare, before any union
    /// is read: an enum named by its arms is numbered past them, and a
    /// union written in place with an alias's arms reads as the alias's
    /// enum. A top-level alias of any other union names the enum that
    /// union reads as, the first of them in the IR's order.
    pub(crate) fn name_aliases(&self, items: &'a [Decl]) {
        let root = At::default();
        let mut aliases = Vec::new();
        self.aliases_of(items, &root, &mut aliases);
        let kinds: Vec<Kind> = aliases
            .iter()
            .map(|(loc, a)| self.alias_kind(loc, a))
            .collect();
        for ((loc, a), kind) in aliases.iter().zip(&kinds) {
            let own = self.type_ident(loc).to_string();
            let (t, any) = (alias_type(loc), Context::default());
            if loc.path.len() == 1 && a.tparams.is_empty() && self.is_union(&t, &any) {
                let key = self.arms_key(&t, &any);
                let mut table = self.unions.borrow_mut();
                table.named_arms.entry(key).or_insert(t.clone());
            }
            let union = self.arms_key(&t, &any);
            match kind {
                Kind::Literals(arms) => {
                    let module = self.module_of(loc);
                    let mut table = self.unions.borrow_mut();
                    table.name(&arms.key, own, module, None);
                    let key = arms.key.clone();
                    table.variables.entry(union).or_insert(key);
                }
                Kind::Whole(w) if w.readable && !w.empties => {
                    let mut table = self.unions.borrow_mut();
                    table.name(&w.arms.key, w.name.clone(), self.module_of(loc), None);
                }
                // The top level is the output's: a module's own is its
                // `pub mod`, but for the one the output binds.
                Kind::Plain if self.module_of(loc).is_empty() && a.tparams.is_empty() => {
                    let read = self.read_arms(&alias_type(loc), &Context::default());
                    let Ok(Some(arms)) = read else { continue };
                    // A variable takes the enum of one too.
                    let plain = matches!(self.symbols.empties(&t, &any), (_, false, false));
                    let literals = self.literal_key(&t, &any);
                    let mut table = self.unions.borrow_mut();
                    let written = (t.clone(), union.clone());
                    table.declared.entry(literals).or_insert(written);
                    if plain {
                        let key = arms.key.clone();
                        table.variables.entry(union).or_insert(key);
                    }
                    if table.named(&arms.key).is_some() {
                        continue;
                    }
                    let name = match loc.module {
                        None => own,
                        Some(_) => table.declare(&own),
                    };
                    let item = self.enum_item(&ident(&name), &arms, None);
                    // It is the enum its union reads as, under the
                    // alias's name, and tells what it holds read or not.
                    let i = table.name(&arms.key, name, Vec::new(), Some(item));
                    table.tells_shapes(i, &arms);
                }
                _ => {}
            }
        }
    }

    /// The item the alias `a` of `at` declares.
    pub(crate) fn alias_item(&self, a: &'a Alias, at: &At<'a>) -> Result<TokenStream, Unbound> {
        let loc = at.loc(&a.name);
        let id = self.type_ident(&loc);
        let reexport = self
            .reexported(&loc)
            .map(|name| quote! { pub use #id as #name; });
        let kind = self.alias_kind(&loc, a);
        match &kind {
            Kind::Literals(arms) => {
                let item = self.enum_item(&id, arms, Some(at));
                return Ok(quote! { #item #reexport });
            }
            Kind::Whole(w) => {
                let item = self.whole_item(w);
                return Ok(quote! { #item #reexport });
            }
            Kind::Recursive | Kind::Plain => {}
        }
        let (t, any) = (alias_type(&loc), Context::default());
        let cx = at.cx().with_tparams(&a.tparams);
        let (_, undefined, null) = self.symbols.empties(&a.ty, &cx);
        let empties = undefined || null;
        let union = matches!(kind, Kind::Plain) && self.is_union(&t, &any);
        if union && self.module_of(&loc).is_empty() && a.tparams.is_empty() {
            // The enum its union reads as is the alias's, or an earlier
            // alias's.
            if let Some(arms) = self.read_arms(&t, &any)? {
                let table = self.unions.borrow();
                match table.named(&arms.key) {
                    Some((name, _)) if id == name => return Ok(quote! {}),
                    Some((name, module)) if !empties => {
                        let first = self.path_to(module, name, at);
                        return Ok(quote! {
                            #[allow(dead_code)]
                            pub type #id = #first;
                        });
                    }
                    _ => {}
                }
            }
        }
        let mono = self.options.experimental_generic_mono;
        // Under mono an alias without type parameters is read through,
        // so one admitting an empty is the carrier a read of it takes.
        let pos = match (
            mono && a.tparams.is_empty() && empties,
            self.is_enum(&a.ty, &cx),
        ) {
            (true, _) => Pos::Param,
            (false, true) => Pos::Ret,
            (false, false) => Pos::Inner,
        };
        let target = self.ty(&a.ty, &cx, at, pos)?;
        let text = target.to_string();
        // An alias of any value names nothing its uses don't, each
        // reading through it to its arms.
        let dead = union && a.tparams.is_empty() && reexport.is_none() && text == "JsValue";
        if id == text || dead {
            return Ok(quote! {});
        }
        let at_default = if mono { Pos::Param } else { Pos::Inner };
        let generics = self.alias_params(&a.tparams, &target, &cx, at, at_default)?;
        Ok(quote! {
            #[allow(dead_code)]
            pub type #id #generics = #target;
            #reexport
        })
    }

    /// The type parameters a Rust alias of `target` declares, of the
    /// `tparams` its IR alias does. Rust rejects one its alias doesn't
    /// use, so one `target` doesn't mention is dropped; a trailing run
    /// keep their defaults, up to one naming a dropped parameter.
    fn alias_params(
        &self,
        tparams: &[TypeParam],
        target: &TokenStream,
        cx: &Context<'_>,
        at: &At<'_>,
        pos: Pos,
    ) -> Result<Option<TokenStream>, Unbound> {
        let kept = |p: &TypeParam| mentions(target, &p.name);
        let dropped = |d: &Type| {
            let mut found = false;
            d.walk(&mut |t| {
                if let Type::Named(r) = t {
                    let named = |p: &&TypeParam| r.path.segments == [p.name.as_str()];
                    found |= tparams.iter().filter(|p| !kept(p)).any(|p| named(&p));
                }
            });
            found
        };
        let mut params = Vec::new();
        let mut trailing = true;
        for p in tparams.iter().rev().filter(|p| kept(p)) {
            let name = ident(&p.name);
            let default = match &p.default {
                // Shapes are the object each is: an alias's default is no
                // argument of a class, which stays any value.
                Some(d) if trailing && !dropped(d) && self.is_shapes(d, cx) => {
                    Some(self.ty(&self.objects(d, cx), cx, at, pos)?)
                }
                Some(d) if trailing && !dropped(d) => {
                    let d = match self.default_named(d, cx) {
                        Some(false) => &Type::Str,
                        _ => d,
                    };
                    Some(self.ty(d, cx, at, pos)?)
                }
                _ => None,
            };
            trailing &= default.is_some();
            params.push(match default {
                Some(d) => quote! { #name = #d },
                None => quote! { #name },
            });
        }
        params.reverse();
        Ok((!params.is_empty()).then(|| quote! { <#(#params),*> }))
    }

    /// Whether `t`, written in `cx`, is an enum: one Rust declares, or an
    /// alias of literals, through the aliases of either.
    pub(crate) fn is_enum(&self, t: &Type, cx: &Context<'_>) -> bool {
        let Type::Named(r) = t else { return false };
        match self.symbols.resolve_decl(&r.path, cx) {
            Some((loc, TypeDecl::Enum(e))) => {
                let lib = self.symbols.lib_of(&r.path, cx);
                self.numeric(&loc, lib, e).is_some()
            }
            Some((loc, TypeDecl::Alias(a))) if self.symbols.lib_of(&r.path, cx).is_none() => {
                match (self.alias_kind(&loc, a), self.symbols.unfold(r, cx)) {
                    (Kind::Literals(_), _) => true,
                    (Kind::Plain, Some((_, next))) => self.is_enum(&next, cx),
                    _ => false,
                }
            }
            _ => false,
        }
    }

    /// The Rust type of a reference `r`, written in `cx`, to the alias
    /// `a` the IR or the lib `lib` declares at `loc`.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn alias_ref(
        &self,
        r: &TypeRef,
        loc: &Location,
        a: &Alias,
        lib: Option<usize>,
        cx: &Context<'_>,
        at: &At<'_>,
        pos: Pos,
    ) -> Result<TokenStream, Unbound> {
        // js_sys declares none of a lib's aliases.
        if lib.is_some() {
            let name = r.path.segments.join(".");
            return Err(format!("the lib declaration `{name}`"));
        }
        match self.alias_kind(loc, a) {
            Kind::Recursive => {
                let path = self.type_path(loc, TypeDecl::Alias(a), None, cx, at)?;
                let args = self.type_args(r, &a.tparams, cx, at, Pos::Param, None)?;
                return Ok(handle(quote! { #path #args }, pos));
            }
            Kind::Literals(arms) => {
                let path = self.type_path(loc, TypeDecl::Alias(a), None, cx, at)?;
                let ints = matches!(arms.variants[0].ty, Type::Lit(Literal::Int(_)));
                return self.enum_at(path, ints, cx, at, pos);
            }
            Kind::Whole(w) => {
                if let Some(whole) = self.whole_ref(&w, at, pos) {
                    return Ok(whole);
                }
            }
            // An instance is declared where it is taken whole or read:
            // inside a list it is the enum its arms read as.
            Kind::Plain if matches!(pos, Pos::Arg | Pos::Opt | Pos::Ret | Pos::RetJs) => {
                let whole = self.instance(r, cx);
                if let Some(whole) = whole.and_then(|w| self.whole_ref(&w, at, pos)) {
                    return Ok(whole);
                }
            }
            Kind::Plain => {}
        }
        let (_, t) = self.symbols.unfold(r, cx).ok_or("alias")?;
        self.ty(&t, cx, at, pos)
    }

    /// An enum named `path` at `pos`: itself where it crosses as its
    /// value, and elsewhere the primitive it carries, a number for one of
    /// `ints` and a string for any other.
    pub(crate) fn enum_at(
        &self,
        path: TokenStream,
        ints: bool,
        cx: &Context<'_>,
        at: &At<'_>,
        pos: Pos,
    ) -> Result<TokenStream, Unbound> {
        if self.holds_enum(pos, true) {
            return Ok(path);
        }
        let carried = match ints {
            true => Type::Scalar(Scalar::F64),
            false => Type::Str,
        };
        self.ty(&carried, cx, at, pos)
    }

    /// The argument enum `w` at `pos`, where its alias is the enum
    /// there: as an argument, and as a read where it is readable.
    fn whole_ref(&self, w: &Whole, at: &At<'_>, pos: Pos) -> Option<TokenStream> {
        let mono = self.options.experimental_generic_mono;
        let here = self.rust_mod_at(at);
        let module = w.module.as_ref().unwrap_or(&here);
        let path = self.path_to(module, &w.name, at);
        match pos {
            Pos::Arg if mono => {
                let alias = self.path_to(module, &w.alias, at);
                Some(quote! { impl #alias })
            }
            Pos::Arg | Pos::Opt => Some(path),
            Pos::Ret | Pos::RetJs if w.readable && w.empties => Some(quote! { Option<#path> }),
            Pos::Ret | Pos::RetJs if w.readable => Some(path),
            Pos::Elem if mono && w.readable && !w.empties => Some(path),
            // A list given is never read: it holds what an argument takes.
            Pos::ElemArg if mono && (w.readable || w.erased) && !w.empties => Some(path),
            _ => None,
        }
    }

    /// The arm of a parameter of type `t` that takes an argument enum
    /// whole: anything converting into the enum, through a wrapper, and
    /// under mono anything of the alias's trait.
    pub(crate) fn whole_arm(&self, t: &Type, cx: &Context<'_>, at: &At<'_>) -> Option<Arm> {
        let Type::Named(r) = t else { return None };
        let (loc, TypeDecl::Alias(a)) = self.symbols.resolve_decl(&r.path, cx)? else {
            return None;
        };
        if self.symbols.lib_of(&r.path, cx).is_some() {
            return None;
        }
        let w = match self.alias_kind(&loc, a) {
            Kind::Whole(w) => w,
            Kind::Plain => self.instance(r, cx)?,
            _ => return None,
        };
        let rust = self.whole_ref(&w, at, Pos::Arg)?;
        let given = match self.options.experimental_generic_mono {
            true => Given::Param(rust),
            false => Given::Into(rust),
        };
        Some(Arm {
            given,
            ..self.arm(t, quote! {}, cx)
        })
    }

    /// Whether a parameter of type `t` binds per arm though the IR takes
    /// it whole: an alias of a union with a value arm, which Rust
    /// declares no enum for.
    pub(crate) fn expands(&self, t: &Type, cx: &Context<'_>) -> bool {
        let literal = |a: &Type| matches!(a, Type::Lit(_));
        matches!(t, Type::Named(r) if r.args.is_empty())
            && self.is_union(t, cx)
            && !self.written(t, cx).iter().all(literal)
    }

    /// The enum of an argument enum alias, with a conversion from each
    /// arm's own Rust types. Under mono the alias's name is a trait those
    /// types implement, and the enum too.
    fn whole_item(&self, w: &Whole) -> TokenStream {
        let name = ident(&w.name);
        let item = self.enum_item(&name, &w.arms, None);
        let conversions = conversions(&name, &w.arms.variants);
        if !self.options.experimental_generic_mono {
            return quote! { #item #conversions };
        }
        let alias = ident(&w.alias);
        let mut arguments: Vec<TokenStream> = Vec::new();
        let mut expected: Vec<String> = Vec::new();
        for v in &w.arms.variants {
            let (sources, label) = sources(v);
            expected.push(label);
            for (source, _) in sources {
                if !arguments
                    .iter()
                    .any(|a| a.to_string() == source.to_string())
                {
                    arguments.push(source);
                }
            }
        }
        // rustc lists few implementors, so the error names the arms.
        let message = format!("`{{Self}}` is not a `{alias}`");
        let label = match expected.split_last() {
            Some((last, [])) => format!("expected {last}"),
            Some((last, rest)) => format!("expected {} or {last}", rest.join(", ")),
            None => String::new(),
        };
        quote! {
            #[diagnostic::on_unimplemented(message = #message, label = #label)]
            pub trait #alias: ::wasm_bindgen::convert::IntoWasmAbi {}
            #(impl #alias for #arguments {})*
            impl #alias for #name {}
            #item
            #conversions
        }
    }
}

/// Whether `tokens` name `name` on its own: not as a segment of a path
/// (`cf::Env`).
fn mentions(tokens: &TokenStream, name: &str) -> bool {
    let mut in_path = false;
    tokens.clone().into_iter().any(|t| {
        let after_path = std::mem::replace(
            &mut in_path,
            matches!(&t, TokenTree::Punct(p) if p.as_char() == ':'),
        );
        match t {
            TokenTree::Ident(id) => !after_path && id == name,
            TokenTree::Group(g) => mentions(&g.stream(), name),
            _ => false,
        }
    })
}

/// The Rust types the variant `v` of an argument enum takes, each with
/// the expression making its payload of `value` (none for a type only
/// the trait takes), and what an error calls the arm.
fn sources(v: &Variant) -> (Vec<(TokenStream, TokenStream)>, String) {
    let payload = v.payload.clone().unwrap_or_default();
    let string = quote! { ::std::string::String };
    let js = quote! { ::js_sys::JsString };
    let by_handle = || {
        vec![
            (payload.clone(), quote! { value }),
            (quote! { &#payload }, quote! { value.clone() }),
        ]
    };
    match &v.ty {
        Type::Str => {
            // The trait takes what `JsStringLike` does.
            let sources = vec![
                (quote! { &str }, quote! { #string::from(value) }),
                (string.clone(), quote! { value }),
                (quote! { &#string }, quote! { value.clone() }),
                (quote! { &::std::boxed::Box<str> }, quote! {}),
                (quote! { &::std::borrow::Cow<'_, str> }, quote! {}),
                (js.clone(), quote! { #string::from(value) }),
                (quote! { &#js }, quote! { #string::from(value) }),
            ];
            (sources, "string".into())
        }
        Type::Scalar(Scalar::Bool) => (vec![(payload, quote! { value })], "boolean".into()),
        Type::Scalar(_) => (vec![(payload, quote! { value })], "number".into()),
        _ if v.view => {
            let mut sources = by_handle();
            for view in VIEWS {
                let view = ident(view);
                let view = quote! { ::js_sys::#view };
                sources.push((view.clone(), quote! { #payload::from(value) }));
                sources.push((quote! { &#view }, quote! { #payload::from(value.clone()) }));
            }
            (sources, "ArrayBufferView".into())
        }
        _ => {
            let path = payload.to_string().replace(' ', "");
            let last = path.rsplit("::").next().unwrap_or(&path).to_string();
            (by_handle(), last)
        }
    }
}

/// `From` each source of each of `variants` for the enum `name`.
fn conversions(name: &syn::Ident, variants: &[Variant]) -> TokenStream {
    let mut out = Vec::new();
    for v in variants {
        let variant = ident(&v.name);
        let converting = sources(v)
            .0
            .into_iter()
            .filter(|(_, make)| !make.is_empty());
        for (source, make) in converting {
            out.push(quote! {
                impl ::core::convert::From<#source> for #name {
                    fn from(value: #source) -> Self {
                        Self::#variant(#make)
                    }
                }
            });
        }
    }
    quote! { #(#out)* }
}

/// The declarations that are an element of a literal-only type
/// parameter's bound, as the enum standing for one literal is (IR.md §8).
pub(crate) fn bound_elements<'a>(
    symbols: &Symbols<'_>,
    items: &'a [Decl],
    at: &At<'a>,
    out: &mut HashSet<Location>,
) {
    let mut bound = |tparams: &[TypeParam]| {
        for p in tparams {
            let Some(Bound::In(elements)) = &p.bound else {
                continue;
            };
            out.extend(elements.iter().filter_map(|e| match e {
                Type::Named(r) => Some(symbols.resolve_decl(&r.path, &at.cx())?.0),
                _ => None,
            }));
        }
    };
    let mut inner = Vec::new();
    for d in items {
        match d {
            Decl::Class(c) => bound(&c.tparams),
            Decl::Alias(a) => bound(&a.tparams),
            Decl::Namespace(n) => inner.push((&n.items, at.inside(&n.name))),
            Decl::Module(m) => {
                let at = At {
                    module: Some(&m.spec),
                    ns: Vec::new(),
                };
                inner.push((&m.items, at))
            }
            Decl::Enum(_) | Decl::Member(_) => {}
        }
    }
    for (items, at) in inner {
        bound_elements(symbols, items, &at, out);
    }
}

#[cfg(test)]
mod tests {
    use crate::{rust, GenerateOptions};

    fn has(out: &str, item: &str) {
        assert!(out.contains(item), "no `{item}` in:\n{out}");
    }

    #[test]
    fn a_default_of_shapes_is_an_object_in_either_mode() {
        let ir = "ir 1;\ninterface S { get a(): f64; }\ninterface T { get b(): f64; }\ninterface Of<E> { get e(): E; }\ntype Either = S | T;\ntype Handler<E = Either> = fn(Of<E>);";
        for options in [GenerateOptions::new(), mono()] {
            has(&rust(ir, &options), "pub type Handler<E = Object> =");
        }
    }

    #[test]
    fn a_default_of_shapes_keeps_the_carrier_of_its_empties() {
        let ir = "ir 1;\ninterface A { get a(): f64; }\ninterface B { get b(): f64; }\ninterface Ev<E> { get e(): E; }\ntype H<E = (A | B)?> = fn(Ev<E>);\ntype N<E = (A | B)!> = fn(Ev<E>);";
        let out = rust(ir, &GenerateOptions::new());
        has(&out, "pub type H<E = JsOption<Object>> =");
        has(&out, "pub type N<E = JsNullable<Object>> =");
        let out = rust(ir, &mono());
        has(&out, "pub type H<E = Option<Object>> =");
        has(&out, "pub type N<E = Nullable<Object>> =");
    }

    #[test]
    fn a_list_given_holds_an_argument_enum_no_read_tells_apart() {
        let ir = "ir 1;\ntype Part = buffer | Blob | str;\nclass Blob { static a(parts: arr<Part>); static b(parts: arr<Part>?, n: f64); static c(): arr<Part>; }";
        let out = rust(ir, &mono());
        has(&out, "pub fn a(parts: &[PartKind]);");
        has(&out, "pub fn b(parts: Option<&[PartKind]>, n: f64);");
        has(&out, "pub fn c() -> Vec<BufferOrBlobOrStr>;");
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
    fn a_path_naming_a_parameter_in_a_segment_does_not_use_it() {
        check("ir 1;\nnamespace Cf { class Env {} }\ntype Handler<Env = Cf.Env> = fn(Cf.Env);\nuse(h: Handler<str>);", &GenerateOptions::new(), &["pub type Handler = Function<fn(cf::Env) -> Undefined>;"]);
    }

    #[test]
    fn a_key_is_a_string_and_an_index_the_type_every_key_gives() {
        check("ir 1;\nclass Event {}\nclass Message extends Event {}\ninterface Map { get message(): Message; get close(): Message; }\nclass Socket { last<K in keyof Map>(key: K): Map[K]; on<K in keyof Map>(key: K, handler: fn(Map[K])); }", &GenerateOptions::new(), &["pub fn last(this: &Socket, key: &str) -> Message;", "pub fn on(this: &Socket, key: &str, handler: &Function<fn(Message) -> Undefined>);"]);
    }

    #[test]
    fn an_associated_type_reads_at_its_bound() {
        check("ir 1;\ntype Unit_ = \"hour\" | \"minute\";\ntype Hour = \"hour\";\ninterface Rounding<U in (Unit_, Hour)> { type Plural = match U { Unit_ => \"hours\" | \"minutes\", Hour => \"hours\" }; get unit(): Plural; }", &GenerateOptions::new(), &["-> HoursOrMinutes;"]);
    }

    #[test]
    fn a_numeric_enum_is_signed_where_a_value_is_negative() {
        check("ir 1;\nenum Level: i32 { Low = 0; High = 1; }\nenum Step: i32 { Back = -1; On = 1; }\nuse(l: Level, s: Step);", &GenerateOptions::new(), &[
                "#[repr(u32)]\npub enum Level {\n    Low = 0u32,\n    High = 1u32,\n}",
                "#[repr(i32)]\npub enum Step {\n    Back = -1i32,\n    On = 1i32,\n}",
            ]);
    }

    #[test]
    fn an_arm_that_repeats_another_is_a_constant_of_its_variant() {
        check("ir 1;\nenum Kind { @js(\"text\") Text; Default = .Text; Usual = .Default; }\nuse(k: Kind);", &GenerateOptions::new(), &[
                "pub enum Kind {\n    Text = \"text\",\n}",
                "pub const Default: Kind = Kind::Text;",
                "pub const Usual: Kind = Kind::Text;",
            ]);
    }

    #[test]
    fn the_statics_of_an_enum_are_the_functions_of_a_module() {
        check("ir 1;\nenum Level: i32 { Low = 0; static parse(s: str): Level; }\nuse(l: Level);", &GenerateOptions::new(), &["pub mod level {", "#[wasm_bindgen(js_namespace = \"Level\")]\n        pub fn parse(s: &str) -> super::Level;"]);
    }

    #[test]
    fn an_alias_of_literals_is_an_enum_under_its_name() {
        check("ir 1;\ntype Mode = \"fast\" | \"slow\";\ntype Step = -1 | 0 | 1;\ntype Same = Mode;\ntype One = \"only\";\nset(m: Mode, s: Step): \"fast\" | \"slow\";", &GenerateOptions::new(), &["#[derive(Debug, Clone, Copy, PartialEq, Eq)]\npub enum Mode {\n    Fast = \"fast\",\n    Slow = \"slow\",\n}", "#[repr(i32)]\npub enum Step {\n    Neg1 = -1i32,\n    N0 = 0i32,\n    N1 = 1i32,\n}", "pub type Same = Mode;", "pub type One = JsString;", "pub fn set(m: Mode, s: Step) -> Mode;"]);
    }

    #[test]
    fn an_enum_inside_a_type_is_the_primitive_it_carries() {
        let ir = "ir 1;\nenum E { @js(\"a\") A; @js(\"b\") B; }\nenum N: u32 { One = 1; }\ntype L = \"x\" | \"y\";\nclass Holder<T> {}\nlist(a: arr<E>): arr<N>;\nheld(): Holder<L>;\ncall(f: fn(E) -> N);\nmaybe(l: L?): E?;";
        let out = rust(ir, &GenerateOptions::new());
        all(
            &out,
            &[
                "pub fn list(a: &[String]) -> Vec<f64>;",
                "pub fn held() -> Holder<JsString>;",
                "pub fn call(f: &Function<fn(JsString) -> Number>);",
                "pub fn maybe(l: Option<L>) -> Option<E>;",
            ],
        );
        let out = rust(ir, &mono());
        all(
            &out,
            &[
                "pub fn list(a: &[E]) -> Vec<N>;",
                "pub fn held() -> Holder<L>;",
                "pub fn call(f: &Function<fn(JsString) -> Number>);",
            ],
        );
    }

    #[test]
    fn an_alias_of_value_arms_is_an_enum_an_argument_converts_into() {
        let out = rust(
            "ir 1;\nclass Day {}\ntype DayLike = Day | str;\ninterface Cal { find(day: DayLike): DayLike; set day(value: DayLike); }\nnext(): Day | str;",
            &GenerateOptions::new(),
        );
        has(
            &out,
            "#[wasm_bindgen(private)]\n#[derive(Clone, Debug)]\npub enum DayLike {\n    Day(Day),\n    String(String),\n}",
        );
        for source in [
            "Day",
            "&Day",
            "&str",
            "::std::string::String",
            "&::js_sys::JsString",
        ] {
            has(
                &out,
                &format!("impl ::core::convert::From<{source}> for DayLike {{"),
            );
        }
        all(&out, &["fn __find(this: &Cal, day: DayLike) -> DayLike;", "pub fn find(&self, day: impl ::core::convert::Into<DayLike>) -> DayLike {\n        self.__find(day.into())\n    }", "pub fn set_day(&self, val: impl ::core::convert::Into<DayLike>) {", "pub fn next() -> DayLike;"]);
    }

    #[test]
    fn under_mono_the_alias_is_a_trait_and_its_enum_a_kind() {
        let out = rust(
            "ir 1;\nclass Day {}\ntype DayLike = Day | f64;\nfind(day: DayLike): DayLike;\nmaybe(day: DayLike?);",
            &mono(),
        );
        has(
            &out,
            "#[diagnostic::on_unimplemented(\n    message = \"`{Self}` is not a `DayLike`\",\n    label = \"expected Day or number\"\n)]\npub trait DayLike: ::wasm_bindgen::convert::IntoWasmAbi {}",
        );
        for arg in ["Day", "&Day", "f64", "DayLikeKind"] {
            has(&out, &format!("impl DayLike for {arg} {{}}"));
        }
        all(
            &out,
            &[
                "pub enum DayLikeKind {\n    Day(Day),\n    F64(f64),\n}",
                "pub fn find(day: impl DayLike) -> DayLikeKind;",
                "pub fn maybe(day: Option<DayLikeKind>);",
            ],
        );
    }

    #[test]
    fn an_alias_a_read_cannot_tell_apart_is_an_argument_enum_only() {
        check("ir 1;\ninterface A { get a(): f64; }\ninterface B { get b(): f64; }\ntype Fields = A | B | str;\ntype Body = str | buffer;\nread(): Fields;\nbody(b: Body): Body;", &GenerateOptions::new(), &["pub enum Fields {\n    A(A),\n    B(B),\n    String(String),\n}", "pub fn read() -> StrOrObject;", "pub enum Body {\n    String(String),\n    ArrayBuffer(ArrayBuffer),\n    Object(Object),\n}", "impl ::core::convert::From<&::js_sys::DataView> for Body {", "fn __body(b: Body) -> StrOrBuffer;"]);
    }

    #[test]
    fn an_alias_is_a_rust_alias_of_the_parameters_its_type_names() {
        check("ir 1;\nclass Pair<A, B> {}\ntype Name = str;\ntype Skip<A, B, C> = Pair<A, C>;\ntype Chained<T, U = T> = Pair<U, U>;\ntype WithDefault<T, U = str> = Pair<T, U>;\ntype Maybe<T> = T?;\ntype Loose<T> = T | f64;\nskip(value: Skip<str, f64, bool>, n: Name): Maybe<Name>;", &GenerateOptions::new(), &[
                "#[allow(dead_code)]\npub type Name = JsString;",
                "pub type Skip<A, C> = Pair<A, C>;",
                "pub type Chained<U> = Pair<U, U>;",
                "pub type WithDefault<T, U = JsString> = Pair<T, U>;",
                "pub type Maybe<T> = JsOption<T>;",
                "pub type Loose = JsValue;",
                "pub fn skip(value: &Pair<JsString, Boolean>, n: &str) -> Option<String>;",
            ]);
    }

    #[test]
    fn the_first_top_level_alias_of_a_union_names_the_enum_it_reads_as() {
        let out = rust(
            "ir 1;\nnamespace N { type Inner = f64 | arr<Any>; get(): Inner; }\ntype Key = f64 | arr<Any>;\ntype Other = f64 | arr<Any>;\nkey(): Key;\nwritten(): f64 | arr<Any>;",
            &GenerateOptions::new(),
        );
        all(
            &out,
            &[
                "pub fn get() -> Key;",
                "pub fn key() -> Key;",
                "pub fn written() -> Key;",
                "pub type Other = Key;",
                "pub enum Key {\n    F64(f64),\n    VecOfJsValue(Vec<JsValue>),\n}",
            ],
        );
        assert!(!out.contains("Inner"), "{out}");
    }

    #[test]
    fn an_alias_that_reaches_itself_is_named_where_it_is_used() {
        check("ir 1;\ntype Next<T> = fn(Next<T>);\ntype Step = Next<f64>;\nstep(next: Next<str>, s: Step);", &GenerateOptions::new(), &[
                "pub type Next<T> = Function<fn(Next<T>) -> Undefined>;",
                "pub type Step = Next<Number>;",
                "pub fn step(next: &Next<JsString>, s: &Next<Number>);",
            ]);
    }

    #[test]
    fn an_instance_of_a_generic_alias_is_an_enum_named_for_its_arguments() {
        check("ir 1;\ntype Loose<T> = T | f64;\ntype Wrapped<T = str> = T | f64;\nloose(x: Loose<str>): Loose<bool>;\nwrapped(x: Wrapped);", &GenerateOptions::new(), &[
                "fn __loose(x: LooseStr) -> LooseBool;",
                "pub fn loose(x: impl ::core::convert::Into<LooseStr>) -> LooseBool {",
                "pub enum LooseStr {\n    String(String),\n    F64(f64),\n}",
                "impl ::core::convert::From<bool> for LooseBool {",
                "pub fn wrapped(x: &str);",
                "pub fn wrapped_with_f64(x: f64);",
            ]);
    }

    #[test]
    fn an_enum_of_one_arm_a_binding_names_is_declared() {
        let ir = "ir 1;\nenum Hour { @js(\"hour\") Hour; }\ntick(h: Hour): Hour;";
        for options in [GenerateOptions::new(), mono()] {
            let out = rust(ir, &options);
            has(&out, "pub enum Hour {\n    Hour = \"hour\",\n}");
        }
    }

    #[test]
    fn the_enum_of_one_literal_is_declared_only_where_an_argument_reads_as_it() {
        let ir = "ir 1;\ninterface Q<U in (\"hour\" | \"minute\", Hour)> { get u(): U; }\nenum Hour { @js(\"hour\") Hour; }\nuse(q: Q<Hour>);";
        let out = rust(ir, &GenerateOptions::new());
        has(&out, "pub fn use_(q: &Q<JsString>);");
        assert!(!out.contains("pub enum Hour"), "{out}");
        check(
            ir,
            &mono(),
            &[
                "pub fn use_(q: &Q<Hour>);",
                "pub enum Hour {\n    Hour = \"hour\",\n}",
            ],
        );
    }

    #[test]
    fn an_argument_enum_has_nine_arms_at_most_named_from_its_alias() {
        let ir = "ir 1;\nclass A {}\nclass B {}\nnamespace N { class C {} type E = C | str; f(e: E); }\ntype Nine = A | B | str | f64 | bool | bigint | N.C | Int8Array | Uint8Array;\ntype Many = Nine | Int16Array;\ng(m: Many);\nh(n: Nine);";
        let out = rust(ir, &GenerateOptions::new());
        has(
            &out,
            "pub enum E {\n        C(C),\n        String(String),\n    }",
        );
        has(&out, "impl ::core::convert::From<&Uint8Array> for Nine {");
        assert!(!out.contains("for Many"), "{out}");
    }

    #[test]
    fn an_alias_of_a_lib_has_no_binding() {
        let ir = "ir 1;\nclass C { style(s: Intl.NumberFormatOptionsStyle); }";
        let out = rust(ir, &GenerateOptions::new());
        assert!(!out.contains("fn "), "{out}");
        let said = crate::warnings(ir, &GenerateOptions::new());
        let skipped = "`C.style`: no binding for the lib declaration \
                       `Intl.NumberFormatOptionsStyle`; skipped";
        assert_eq!(said, skipped);
    }

    #[test]
    fn the_libs_iterator_result_is_the_one_type_js_sys_has_for_it() {
        let ir = "ir 1;\ntype A = IteratorResult<F64, Any>;\ntype B = IteratorResult<F64, Any> | f64;\nclass C { next(): IteratorResult<f64, unit>; i(x: union IteratorResult<F64, Any>); i(x: str); y(a: A): B; }";
        for options in [GenerateOptions::new(), mono()] {
            let out = rust(ir, &options);
            for item in [
                "pub fn next(this: &C) -> IteratorNext<Number>;",
                "pub fn i(this: &C, x: &IteratorNext<Number>);",
                "pub fn y(this: &C, a: &IteratorNext<Number>) -> B;",
                "pub type A = IteratorNext<Number>;",
                "IteratorNext(IteratorNext<Number>),",
            ] {
                has(&out, item);
            }
            assert_eq!(crate::warnings(ir, &options), "");
        }
    }

    #[test]
    fn an_alias_in_a_module_of_its_own_names_no_enum() {
        let ir = "ir 1;\nmodule \"pkg\" { class A {} type Who = A | \"anon\"; f(): Who; export { A, f, Who }; }\nmodule \"other\" { class B {} type Who = B | \"none\"; g(): Who; export { B, g, Who }; }";
        let roots = ["pkg", "other"].map(|m| ts_gen_abi::surface::Root::Module(m.into()));
        let out = rust(ir, &GenerateOptions::new().roots(roots.to_vec()));
        for item in [
            "pub fn f() -> AOrAnon;",
            "pub fn g() -> BOrNone;",
            "pub enum AOrAnon {",
            "pub enum BOrNone {",
        ] {
            has(&out, item);
        }
        assert!(!out.contains("Who"), "{out}");
        // The module the output binds is its top level.
        let options = GenerateOptions::new().roots(roots.to_vec());
        let ir = ts_gen_abi::text::parse(ir).expect("the IR parses");
        let (out, _) = crate::generate_from_ir(ir, Some("pkg"), |_| {}, &options).unwrap();
        for item in [
            "pub fn f() -> Who;",
            "pub enum Who {",
            "pub fn g() -> BOrNone;",
        ] {
            has(&out, item);
        }
    }

    #[test]
    fn a_union_an_alias_declares_by_another_spelling_is_that_alias() {
        let fields = |t: &str, n: &str| {
            format!("get {n}(): {t}; set {n}(value: union {t}); p{n}(x: union {t}): {t}; q{n}(x: ({t})?): arr<{t}>;")
        };
        let class = |t: &str| format!("class K {{ {} }}", fields(t, "a"));
        let literals = "\"\" | \"off\" | \"on\" | f64";
        let aliases = "ir 1;\ntype Base = \"\" | \"off\" | \"on\";\ntype FillF = Base | f64;\n";
        for options in [GenerateOptions::new(), mono()] {
            // The alias's literals written out are the alias's union.
            let written = rust(&format!("{aliases}{}", class(literals)), &options);
            let named = rust(&format!("{aliases}{}", class("FillF")), &options);
            assert_eq!(written, named);
            has(&written, "pub fn a(this: &K) -> FillF;");
            has(&written, "pub fn set_a(this: &K, val: Base);");
            // With no alias of it, the union is the enum of its arms.
            let alone = rust(&format!("ir 1;\n{}", class(literals)), &options);
            has(&alone, "pub fn a(this: &K) -> EmptyOrOffOrOnOrF64;");
            // An alias of a module of its own names no enum.
            let ir = format!("ir 1;\nmodule \"pkg\" {{ type Base = \"\" | \"off\" | \"on\"; type FillF = Base | f64; {} export {{ K, Base, FillF }}; }}", class(literals));
            let roots = vec![ts_gen_abi::surface::Root::Module("pkg".into())];
            let out = rust(&ir, &options.clone().roots(roots));
            has(&out, "pub fn a(this: &K) -> EmptyOrOffOrOnOrF64;");
        }
    }

    #[test]
    fn an_instance_of_a_generic_alias_in_a_list_declares_no_enum_of_its_own() {
        let ir = "ir 1;\nclass Blob2 {}\ntype P<X> = X | str;\na(p: arr<P<Blob2>?>);";
        let out = rust(ir, &GenerateOptions::new());
        has(&out, "pub fn a(p: &[JsValue]);");
        assert!(!out.contains("PBlob2"), "{out}");
        // Under mono the element is the enum its arms read as.
        let out = rust(ir, &mono());
        has(&out, "pub fn a(p: &[Option<Blob2OrStr>]);");
        assert!(!out.contains("PBlob2"), "{out}");
        // An argument still takes the instance whole.
        let ir = "ir 1;\nclass Blob2 {}\ntype P<X> = X | str;\nb(p: P<Blob2>);";
        has(&rust(ir, &mono()), "pub fn b(p: impl PBlob2);");
    }
}
