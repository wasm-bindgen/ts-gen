//! A struct: a plain object that crosses by value (IR.md §4,
//! CONVENTIONS.md, "Structs").
//!
//! wasm-bindgen has no ABI for an object by value, so a struct is a Rust
//! struct of its fields beside a hidden extern type of the JS object,
//! `__<Name>`, with a getter and a setter of each field. A binding that
//! takes or returns one imports the JS-side type, and its wrapper
//! converts, so every crossing is a copy.

use proc_macro2::{TokenStream, TokenTree};
use quote::{format_ident, quote};
use ts_gen_abi::ir::{Class, Field, Member, Struct, Type, TypeRef};
use ts_gen_abi::resolve::{Context, Location, Target, TypeDecl};

use crate::callables::Owner;
use crate::decls::{member_base, overloads};
use crate::names::{fn_ident, ident, At};
use crate::naming::{rustify, Kind, LocalScope, Suffix};
use crate::overloads::Variant;
use crate::scopes::{Key, Naming, Scope};
use crate::sequences::is_js_value;
use crate::types::{handle, Pos, Unbound};
use crate::Gen;

/// True when a JS property name starts with an ASCII uppercase letter and is a
/// valid Rust identifier (such as an export class name `Greeter` or binding
/// `MY_KV`), so preserving its exact casing avoids mangling user-defined names.
fn is_exact_ident(s: &str) -> bool {
    let mut chars = s.chars();
    matches!(chars.next(), Some(c) if c.is_ascii_uppercase())
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

fn at_of(loc: &Location) -> At<'_> {
    let ns_len = loc.path.len().saturating_sub(1);
    At {
        module: loc.module.as_deref(),
        ns: loc.path[..ns_len].iter().map(String::as_str).collect(),
    }
}

/// Which of a struct's two types a path to it names.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Side {
    /// The Rust struct, in a wrapper's signature.
    Rust,
    /// The JS object's hidden type, in an import's.
    Js,
}

/// A type that is a struct by value where a binding converts it: the
/// struct or a list of it, under its empties.
pub(crate) struct Crossed {
    /// The Rust struct's path.
    rust: TokenStream,
    /// The path of the JS object's type.
    js: TokenStream,
    list: bool,
    /// The carriers it is under: one for an `Option`, two with a
    /// `Nullable`.
    carriers: usize,
}

impl Crossed {
    /// The Rust value of `value`, what an import returns.
    pub(crate) fn read(&self, value: TokenStream) -> TokenStream {
        let rust = &self.rust;
        let one = |value: TokenStream| match self.list {
            true => quote! { #value.iter().map(#rust::__from_js).collect() },
            false => quote! { #rust::__from_js(&#value) },
        };
        match self.carriers {
            0 => one(value),
            1 => {
                let one = one(quote! { v });
                quote! { #value.map(|v| #one) }
            }
            _ => {
                let one = one(quote! { v });
                quote! { #value.map(|v| v.map(|v| #one)) }
            }
        }
    }

    /// What an import is passed for `value`, lent as a parameter is.
    fn lent(&self, value: &TokenStream) -> TokenStream {
        let rust = &self.rust;
        match self.list {
            true => quote! { &#value.iter().map(#rust::__to_js).collect::<Vec<_>>() },
            false => quote! { &#rust::__to_js(#value) },
        }
    }

    /// The parameter of an import and what its wrapper passes for its
    /// own, `name`. `spread` is a rest parameter no list of which is
    /// typed, whose wrapper takes the structs.
    pub(crate) fn given(
        &self,
        name: &syn::Ident,
        spread: bool,
    ) -> Result<(TokenStream, Option<TokenStream>, TokenStream), Unbound> {
        let (rust, js) = (&self.rust, &self.js);
        let name = quote! { #name };
        Ok(match (self.carriers, self.list, spread) {
            (0, true, true) => (
                quote! { &[JsValue] },
                Some(quote! { &[#rust] }),
                quote! {
                    &#name
                        .iter()
                        .map(|v| ::wasm_bindgen::JsValue::from(#rust::__to_js(v)))
                        .collect::<Vec<_>>()
                },
            ),
            (_, _, true) => return Err("a rest parameter of a struct".into()),
            (0, true, _) => (quote! { &[#js] }, None, self.lent(&name)),
            (0, false, _) => (quote! { &#js }, None, self.lent(&name)),
            (1, true, _) => (
                quote! { Option<&[#js]> },
                None,
                quote! {
                    #name
                        .map(|v| v.iter().map(#rust::__to_js).collect::<Vec<_>>())
                        .as_deref()
                },
            ),
            (1, false, _) => (
                quote! { Option<&#js> },
                None,
                quote! { #name.map(#rust::__to_js).as_ref() },
            ),
            _ => return Err("a nullable parameter".into()),
        })
    }
}

/// How a field's value, lent from the struct, reaches its setter.
enum Lend {
    Ref,
    Copy,
    Clone,
    Crossed(Crossed),
}

/// The setter of a field: its parameter, and how the value is passed.
struct Lent {
    ty: TokenStream,
    /// The slice mode of a list.
    attr: Option<TokenStream>,
    lend: Lend,
}

impl Lent {
    /// What the setter is passed for `value`: a reference a pattern
    /// binds where `bound`, else the field itself.
    fn pass(&self, value: &TokenStream, bound: bool) -> TokenStream {
        match (&self.lend, bound) {
            (Lend::Ref, true) => quote! { #value },
            (Lend::Ref, false) => quote! { &#value },
            (Lend::Copy, true) => quote! { *#value },
            (Lend::Copy, false) => quote! { #value },
            (Lend::Clone, _) => quote! { #value.clone() },
            (Lend::Crossed(c), true) => c.lent(value),
            (Lend::Crossed(c), false) if c.list => c.lent(value),
            (Lend::Crossed(c), false) => c.lent(&quote! { &#value }),
        }
    }
}

/// One field of a struct, bound.
struct Bound {
    /// Its declaration in the Rust struct.
    declared: TokenStream,
    /// Its getter and setters on the JS object's type.
    imports: TokenStream,
    /// The statement that sets it on the object `js`, of `self`.
    set: TokenStream,
    /// Its initialiser, read off the object `js`.
    get: TokenStream,
}

/// `path` with its last name the hidden one of the JS object's type.
fn js_side(path: TokenStream) -> TokenStream {
    let mut tokens: Vec<TokenTree> = path.into_iter().collect();
    if let Some(TokenTree::Ident(last)) = tokens.last_mut() {
        *last = hidden(last);
    }
    tokens.into_iter().collect()
}

/// The name of the JS object's type of the struct declared as `id`.
fn hidden(id: &syn::Ident) -> syn::Ident {
    use syn::ext::IdentExt;
    format_ident!("__{}", id.unraw())
}

/// The element of `ty`, a `Vec` of it.
fn vec_elem(ty: &TokenStream) -> Option<TokenStream> {
    let ty: syn::TypePath = syn::parse2(ty.clone()).ok()?;
    let last = ty.path.segments.last().filter(|s| s.ident == "Vec")?;
    match &last.arguments {
        syn::PathArguments::AngleBracketed(args) if args.args.len() == 1 => {
            let elem = &args.args[0];
            Some(quote! { #elem })
        }
        _ => None,
    }
}

impl<'a> Gen<'a> {
    /// What `named` makes with a struct named as `side` has it, or, with
    /// none, as no type at all.
    fn sided<T>(&self, side: Option<Side>, named: impl FnOnce() -> T) -> T {
        let before = self.side.replace(side);
        let made = named();
        self.side.set(before);
        made
    }

    /// The Rust type of `t` where a wrapper converts a struct in it: a
    /// parameter's, a result's or a field's. Any other type is as
    /// [`Gen::ty`] has it.
    pub(crate) fn direct(
        &self,
        t: &Type,
        cx: &Context<'_>,
        at: &At<'_>,
        pos: Pos,
    ) -> Result<TokenStream, Unbound> {
        match self.crossed(t, cx, at)? {
            Some(_) => self.sided(Some(Side::Rust), || self.ty(t, cx, at, pos)),
            None => self.ty(t, cx, at, pos),
        }
    }

    /// [`Gen::direct`], as the import states it: the JS object's type
    /// where the wrapper has the struct.
    pub(crate) fn imported(
        &self,
        t: &Type,
        cx: &Context<'_>,
        at: &At<'_>,
        pos: Pos,
    ) -> Result<TokenStream, Unbound> {
        self.sided(Some(Side::Js), || self.ty(t, cx, at, pos))
    }

    /// How `t`, written in `cx`, crosses where it is a struct by value,
    /// through its aliases: `None` for any other type, a struct inside
    /// one included.
    pub(crate) fn crossed(
        &self,
        t: &Type,
        cx: &Context<'_>,
        at: &At<'_>,
    ) -> Result<Option<Crossed>, Unbound> {
        let (core, undefined, null) = self.symbols.empties(t, cx);
        let is_struct = |t: &Type| match t {
            Type::Named(r) => matches!(
                self.symbols.resolve(&r.path, cx),
                Some(Target::Decl(_, TypeDecl::Struct(_)))
            ),
            _ => false,
        };
        let (named, list) = match self.symbols.head(&core, cx) {
            Type::Array(elem) | Type::ArrBox(elem) => match self.symbols.head(&elem, cx) {
                elem if is_struct(&elem) => (elem, true),
                _ => return Ok(None),
            },
            core if is_struct(&core) => (core, false),
            _ => return Ok(None),
        };
        let path = |side| self.sided(Some(side), || self.ty(&named, cx, at, Pos::Ret));
        Ok(Some(Crossed {
            rust: path(Side::Rust)?,
            js: path(Side::Js)?,
            list,
            carriers: usize::from(undefined) + usize::from(null),
        }))
    }

    /// A reference `r` to the struct `s` at `loc`: its Rust struct or
    /// its JS object's type where a wrapper converts between them, and
    /// no type anywhere else.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn struct_ref(
        &self,
        r: &TypeRef,
        loc: &Location,
        s: &Struct,
        lib: Option<usize>,
        cx: &Context<'_>,
        at: &At<'_>,
        pos: Pos,
    ) -> Result<TokenStream, Unbound> {
        let name = r.path.segments.join(".");
        let direct = matches!(
            pos,
            Pos::Arg | Pos::Opt | Pos::Ret | Pos::RetJs | Pos::Elem | Pos::ElemArg
        );
        let Some(side) = self.side.get().filter(|_| direct) else {
            return Err(format!("the struct `{name}` where no wrapper converts it"));
        };
        let mapped = |m: &String| self.externalised.contains(m);
        let path = match lib.is_some() || loc.module.as_ref().is_some_and(mapped) {
            true => self
                .external_path(loc, at)
                .ok_or_else(|| format!("the struct `{name}`, which no crate declares"))?,
            false => {
                if self.unbound_struct(loc, s).is_some() {
                    return Err(format!("the struct `{name}`, which has no binding"));
                }
                self.type_path(loc, TypeDecl::Struct(s), None, cx, at)?
            }
        };
        Ok(handle(
            match side {
                Side::Rust => path,
                Side::Js => js_side(path),
            },
            pos,
        ))
    }

    /// Why the struct `s` at `loc` has no binding, if it has none.
    fn unbound_struct(&self, loc: &Location, s: &Struct) -> Option<Unbound> {
        if let Some(found) = self.unbound_structs.borrow().get(loc) {
            return found.clone();
        }
        // A valid struct doesn't reach itself: one that does is unbound.
        let reached = Some("a struct that reaches itself".to_string());
        self.unbound_structs
            .borrow_mut()
            .insert(loc.clone(), reached);
        let at = At {
            module: loc.module.as_deref(),
            ns: loc.path[..loc.path.len() - 1]
                .iter()
                .map(String::as_str)
                .collect(),
        };
        let found = self.asked(|| self.record(s, &at).err());
        self.unbound_structs
            .borrow_mut()
            .insert(loc.clone(), found.clone());
        found
    }

    /// The struct `s` of `at`: the Rust struct, the JS object's type and
    /// the two conversions between them.
    pub(crate) fn record(&self, s: &Struct, at: &At<'_>) -> Result<TokenStream, Unbound> {
        self.sided(None, || self.record_of(s, at))
    }

    fn record_of(&self, s: &Struct, at: &At<'_>) -> Result<TokenStream, Unbound> {
        let loc = at.loc(&s.name);
        let id = self.type_ident(&loc);
        let js = hidden(&id);
        let mut names = LocalScope::default();
        let mut raw_names = LocalScope::default();
        let mut fields = Vec::new();
        let mut field_names = Vec::new();
        let mut has_non_snake = false;
        for f in &s.fields {
            let exact = is_exact_ident(&f.name);
            let raw = if exact {
                has_non_snake = true;
                ident(&f.name).to_string()
            } else {
                fn_ident(&rustify(Kind::Value, &f.name)).to_string()
            };
            let name = names.declare(&raw, Suffix::Snake);
            let snake = raw_names.declare(
                &fn_ident(&rustify(Kind::Value, &f.name)).to_string(),
                Suffix::Snake,
            );
            let bound = self.field(f, &name, &snake, &js, &at.cx(), at);
            fields.push(bound.map_err(|why| format!("{why}, of its field `{}`", f.name))?);
            field_names.push(name);
        }
        let cx = at.cx();
        let derives_default = self.struct_has_default(s, &cx, 0);
        let derive_attr = match derives_default {
            true => quote! { #[derive(Clone, Debug, Default)] },
            false => quote! { #[derive(Clone, Debug)] },
        };
        let allow_case = has_non_snake.then(|| quote! { #[allow(non_snake_case)] });
        let mut forwards = Vec::new();
        for (f, field_name) in s.fields.iter().zip(&field_names) {
            if let Some((target, tloc)) = self.callable_field_target(&f.ty, &cx) {
                forwards.extend(self.callable_struct_forwards(field_name, target, &tloc, &cx, at));
            }
        }
        // It is whole only with every field, so it has their features.
        let mut features = s.meta.attrs.feature.clone();
        for f in s.fields.iter().flat_map(|f| &f.meta.attrs.feature) {
            if !features.contains(f) {
                features.push(f.clone());
            }
        }
        let features = crate::gates::feature_attr(&features);
        let single_froms =
            self.single_field_struct_froms(s, &loc, &id, &field_names, &features, &cx, at);
        let doc = self.documented(&s.meta);
        let deprecated = |f: &Field| f.meta.attrs.deprecated.is_some();
        let allow = (s.fields.iter().any(deprecated)).then(|| quote! { #[allow(deprecated)] });
        let declared = fields.iter().map(|f| &f.declared);
        let imports = fields.iter().map(|f| &f.imports);
        let sets = fields.iter().map(|f| &f.set);
        let gets = fields.iter().map(|f| &f.get);
        // The object is of no module, wherever the struct is declared.
        let block = self.extern_block(
            &At::default(),
            quote! {
                #features
                #[doc(hidden)]
                #[wasm_bindgen(extends = Object, is_type_of = JsValue::is_object)]
                #[derive(Debug, Clone, PartialEq, Eq)]
                pub type #js;
                #(#imports)*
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
        Ok(quote! {
            #features
            #doc
            #allow_case
            #derive_attr
            pub struct #id {
                #(#declared)*
            }
            #block
            #features
            #allow_case
            impl #id {
                #(#forwards)*
                #[doc(hidden)]
                #allow
                pub fn __to_js(&self) -> #js {
                    let js: #js = ::wasm_bindgen::JsCast::unchecked_into(::js_sys::Object::new());
                    #(#sets)*
                    js
                }
                #[doc(hidden)]
                #allow
                pub fn __from_js(js: &#js) -> #id {
                    #id {
                        #(#gets)*
                    }
                }
            }
            #single_froms
            #reexport
            #(#aliases)*
        })
    }

    /// True when every field of `s` has a Rust type implementing `Default`.
    fn struct_has_default(&self, s: &Struct, cx: &Context<'_>, depth: usize) -> bool {
        if depth > 16 {
            return false;
        }
        s.fields.iter().all(|f| {
            let (core, undefined, null) = self.symbols.empties(&f.ty, cx);
            if undefined || null {
                return true;
            }
            match self.symbols.head(&core, cx) {
                Type::Str | Type::Scalar(_) | Type::ScalarBox(_) => true,
                Type::Array(_) | Type::ArrBox(_) => true,
                Type::Named(r) => match self.symbols.resolve(&r.path, cx) {
                    Some(Target::Decl(loc, TypeDecl::Struct(inner))) => {
                        let icx = at_of(loc).cx();
                        self.struct_has_default(inner, &icx, depth + 1)
                    }
                    _ => false,
                },
                _ => false,
            }
        })
    }

    /// True when `s` is a single non-optional field struct whose field is a
    /// concrete named struct or class (other than itself).
    fn is_single_field_wrapper(&self, s: &Struct, loc: &Location, cx: &Context<'_>) -> bool {
        let [f] = s.fields.as_slice() else {
            return false;
        };
        let (core, undefined, null) = self.symbols.empties(&f.ty, cx);
        if undefined || null {
            return false;
        }
        let Type::Named(r) = self.symbols.head(&core, cx) else {
            return false;
        };
        matches!(
            self.symbols.resolve(&r.path, cx),
            Some(Target::Decl(floc, TypeDecl::Struct(_) | TypeDecl::Class(_))) if floc != loc
        )
    }

    /// Emit `From<T>`, `From<&T>`, and `From<&Self>` on a single-field wrapper
    /// struct (`struct GreeterCallOptions { pub props: GreeterProps }`).
    #[allow(clippy::too_many_arguments)]
    fn single_field_struct_froms(
        &self,
        s: &Struct,
        loc: &Location,
        id: &syn::Ident,
        field_names: &[String],
        features: &TokenStream,
        cx: &Context<'_>,
        at: &At<'_>,
    ) -> TokenStream {
        if !self.is_single_field_wrapper(s, loc, cx) {
            return quote! {};
        }
        let f = &s.fields[0];
        let Ok(inner_ty) = self.bound(|| self.direct(&f.ty, cx, at, Pos::Ret)) else {
            return quote! {};
        };
        let fi = ident(&field_names[0]);
        quote! {
            #features
            impl From<#inner_ty> for #id {
                fn from(#fi: #inner_ty) -> Self {
                    Self { #fi }
                }
            }
            #features
            impl From<&#inner_ty> for #id {
                fn from(#fi: &#inner_ty) -> Self {
                    Self { #fi: #fi.clone() }
                }
            }
            #features
            impl From<&#id> for #id {
                fn from(val: &#id) -> Self {
                    val.clone()
                }
            }
        }
    }

    fn callable_field_target(&self, ty: &Type, cx: &Context<'_>) -> Option<(&Class, Location)> {
        let Type::Named(r) = ty else {
            return None;
        };
        let Target::Decl(loc, TypeDecl::Class(c)) = self.symbols.resolve(&r.path, cx)? else {
            return None;
        };
        // A generic target's signatures name its parameters, which a struct
        // doesn't declare: it is called through the field.
        if c.tparams.is_empty() && c.members.iter().any(|m| !m.is_static && m.is_call()) {
            Some((c, loc.clone()))
        } else {
            None
        }
    }

    /// Emit same-named forwarding methods on a struct for each `@js(call)`
    /// overload of a callable field (leveraging Rust's separate field and
    /// method namespaces). When the sole parameter is a single-field struct
    /// wrapper (`&GreeterCallOptions`), accept `impl Into<GreeterCallOptions>`.
    fn callable_struct_forwards(
        &self,
        field_name: &str,
        target: &Class,
        tloc: &Location,
        cx: &Context<'_>,
        at: &At<'_>,
    ) -> Vec<TokenStream> {
        let tat = at_of(tloc);
        let tcx = self.class_cx(target, &tat);
        let tid = self.type_ident(tloc);
        // The forwarders are written in the struct's module, `at`, and
        // their types resolved in the target's, `tcx`.
        let Ok(tpath) = self.type_path(tloc, TypeDecl::Class(target), None, cx, at) else {
            return Vec::new();
        };
        let owner = Owner::Type {
            ident: &tid,
            path: &tpath,
            tparams: &target.tparams,
            loc: tloc,
            js_class: None,
            private: false,
        };
        let call_members: Vec<&Member> = target
            .members
            .iter()
            .filter(|m| !m.is_static && m.is_call())
            .collect();
        if call_members.is_empty() {
            return Vec::new();
        }
        let scope = Scope::of_members(target.members.iter(), std::iter::empty(), &[]);
        let field_ident = ident(field_name);
        let mut out = Vec::new();
        for set in overloads(call_members.into_iter()) {
            let key = Key::member(set[0]);
            let base = member_base(set[0], &scope, key.as_ref());
            let unbound = |v: &Variant<'_>| {
                let apart = Scope::default();
                self.bound(|| self.callable(v, &owner, &tcx, at, &Naming::new(&apart, None)))
                    .err()
            };
            let mut drop_skip = |_: &Member, _: String| {};
            for v in self.variants(&set, &base, &tcx, at, &unbound, &mut drop_skip) {
                let single_struct_param = (v.member.params.len() == 1)
                    .then(|| {
                        let (core, undefined, null) =
                            self.symbols.empties(&v.member.params[0].ty, &tcx);
                        if undefined || null {
                            return None;
                        }
                        let Type::Named(r) = self.symbols.head(&core, &tcx) else {
                            return None;
                        };
                        let Target::Decl(sloc, TypeDecl::Struct(sc)) =
                            self.symbols.resolve(&r.path, &tcx)?
                        else {
                            return None;
                        };
                        let scx = at_of(sloc).cx();
                        if !self.is_single_field_wrapper(sc, sloc, &scx) {
                            return None;
                        }
                        self.type_path(sloc, TypeDecl::Struct(sc), None, cx, at)
                            .ok()
                    })
                    .flatten();

                let naming = Naming::new(&scope, None);
                let Ok(bindings) = self.bound(|| self.callable(&v, &owner, &tcx, at, &naming))
                else {
                    continue;
                };
                for b in bindings {
                    let Some(w) = b.wrapper else { continue };
                    let Ok(func) = syn::parse2::<syn::ItemFn>(w.item) else {
                        continue;
                    };
                    let target_fn_ident = func.sig.ident.clone();
                    let target_fn_name = target_fn_ident.to_string();
                    let method_name = if target_fn_name == base {
                        field_name.to_string()
                    } else if let Some(rest) = target_fn_name.strip_prefix(&base) {
                        format!("{field_name}{rest}")
                    } else {
                        continue;
                    };
                    let mut sig = func.sig.clone();
                    sig.ident = ident(&method_name);
                    let attrs = &func.attrs;
                    let await_kw = sig.asyncness.is_some().then(|| quote! { .await });
                    let typed_count = sig
                        .inputs
                        .iter()
                        .filter(|i| matches!(i, syn::FnArg::Typed(_)))
                        .count();
                    let mut arg_exprs = Vec::new();
                    for input in &mut sig.inputs {
                        if let syn::FnArg::Typed(pat_ty) = input {
                            if let syn::Pat::Ident(pat_ident) = pat_ty.pat.as_ref() {
                                let arg_id = pat_ident.ident.clone();
                                if typed_count == 1 {
                                    if let Some(opts) = &single_struct_param {
                                        pat_ty.ty = syn::parse_quote!(impl Into<#opts>);
                                        arg_exprs.push(quote! { &#arg_id.into() });
                                        continue;
                                    }
                                }
                                arg_exprs.push(quote! { #arg_id });
                            }
                        }
                    }
                    out.push(quote! {
                        #(#attrs)*
                        pub #sig {
                            self.#field_ident.#target_fn_ident(#(#arg_exprs),*)#await_kw
                        }
                    });
                }
            }
        }
        out
    }

    /// The field `f`, named `name` in Rust (with snake-case import suffix
    /// `snake`), of the struct whose JS object's type is `js`.
    fn field(
        &self,
        f: &Field,
        name: &str,
        snake: &str,
        js: &syn::Ident,
        cx: &Context<'_>,
        at: &At<'_>,
    ) -> Result<Bound, Unbound> {
        let id = ident(name);
        let (getter, setter) = (format_ident!("get_{snake}"), format_ident!("set_{snake}"));
        let nuller = format_ident!("null_{snake}");
        let key = &f.name;
        let ty = self.direct(&f.ty, cx, at, Pos::Ret)?;
        let (core, undefined, null) = self.symbols.empties(&f.ty, cx);
        let owned = self.direct(&core, cx, at, Pos::Ret)?;
        let crossed = self.crossed(&f.ty, cx, at)?;
        let read = match &crossed {
            Some(_) => self.imported(&f.ty, cx, at, Pos::Ret)?,
            None => ty.clone(),
        };
        let value = quote! { js.#getter() };
        let value = match &crossed {
            Some(crossed) => crossed.read(value),
            None => value,
        };
        let lent = self.lent(&core, &owned, cx, at)?;
        let place = quote! { self.#id };
        let v = quote! { v };
        let (here, there) = (lent.pass(&place, false), lent.pass(&v, true));
        let nulled = quote! { js.#nuller(&::wasm_bindgen::JsValue::NULL) };
        let mono = self.options.experimental_generic_mono;
        // The carrier a read of each empty gives, which the value is
        // taken out of: a value that holds its own has none.
        let carried = |carrier: TokenStream| match ty.to_string() == carrier.to_string() {
            true => Ok(()),
            false => Err(format!(
                "the type `{}`",
                ts_gen_abi::text::print_type(&f.ty)
            )),
        };
        let set = match (undefined, null) {
            // An `undefined` is no property.
            _ if is_js_value(&owned) && ty.to_string() == owned.to_string() => quote! {
                if !#place.is_undefined() {
                    js.#setter(#here);
                }
            },
            (false, false) => quote! { js.#setter(#here); },
            (true, false) => {
                carried(quote! { Option<#owned> })?;
                quote! {
                    if let Some(v) = &#place {
                        js.#setter(#there);
                    }
                }
            }
            (false, true) => {
                carried(quote! { Option<#owned> })?;
                quote! {
                    match &#place {
                        Some(v) => js.#setter(#there),
                        None => #nulled,
                    }
                }
            }
            (true, true) if mono => {
                carried(quote! { Nullable<Option<#owned>> })?;
                quote! {
                    match &#place {
                        Nullable::Value(Some(v)) => js.#setter(#there),
                        Nullable::Value(None) => {}
                        Nullable::Null => #nulled,
                    }
                }
            }
            (true, true) => {
                carried(quote! { Option<Nullable<#owned>> })?;
                quote! {
                    match &#place {
                        Some(Nullable::Value(v)) => js.#setter(#there),
                        Some(Nullable::Null) => #nulled,
                        None => {}
                    }
                }
            }
        };
        let nuller = null.then(|| {
            quote! {
                #[wasm_bindgen(method, setter, js_name = #key)]
                fn #nuller(this: &#js, val: &::wasm_bindgen::JsValue);
            }
        });
        let (attr, taken) = (&lent.attr, &lent.ty);
        let doc = self.documented(&f.meta);
        Ok(Bound {
            declared: quote! { #doc pub #id: #ty, },
            imports: quote! {
                #[wasm_bindgen(method, getter, js_name = #key)]
                fn #getter(this: &#js) -> #read;
                #[wasm_bindgen(method, setter, js_name = #key)]
                fn #setter(this: &#js, #attr val: #taken);
                #nuller
            },
            set,
            get: quote! { #id: #value, },
        })
    }

    /// How a field of the type `core`, which admits no empty and reads
    /// as `owned`, is lent to its setter: as a parameter of the type is
    /// given, less what only a caller can choose. A string is a `&str`,
    /// a list a slice in the mode a parameter's has, a scalar and a unit
    /// enum the value, and any other type a reference to what is read.
    fn lent(
        &self,
        core: &Type,
        owned: &TokenStream,
        cx: &Context<'_>,
        at: &At<'_>,
    ) -> Result<Lent, Unbound> {
        if let Some(crossed) = self.crossed(core, cx, at)? {
            let js = &crossed.js;
            let ty = match crossed.list {
                true => quote! { &[#js] },
                false => quote! { &#js },
            };
            let lend = Lend::Crossed(crossed);
            return Ok(Lent {
                ty,
                attr: None,
                lend,
            });
        }
        let lent = |ty: TokenStream, attr: Option<TokenStream>, lend: Lend| Lent { ty, attr, lend };
        if owned.to_string() == "String" {
            return Ok(lent(quote! { &str }, None, Lend::Ref));
        }
        if let Some(elem) = vec_elem(owned) {
            let mode = self.slice_mode(core, false, cx);
            return Ok(lent(quote! { &[#elem] }, mode, Lend::Ref));
        }
        // What a parameter takes by value is passed by value.
        let given = match self.is_buffer(core, cx) {
            true => None,
            false => self.asked(|| self.ty(core, cx, at, Pos::Arg)).ok(),
        };
        // A unit enum is declared `Copy`, as a scalar is.
        let copied = match self.symbols.head(core, cx) {
            Type::Scalar(_) | Type::ScalarBox(_) => true,
            Type::Named(r) => match self.symbols.resolve(&r.path, cx) {
                Some(Target::Decl(loc, TypeDecl::Enum(e))) => {
                    let lib = self.symbols.lib_of(&r.path, cx);
                    self.carried(loc, lib, e).is_some()
                }
                _ => false,
            },
            _ => false,
        };
        Ok(match given {
            Some(given) if given.to_string() == owned.to_string() => match copied {
                true => lent(given, None, Lend::Copy),
                false => lent(given, None, Lend::Clone),
            },
            _ => lent(quote! { &#owned }, None, Lend::Ref),
        })
    }

    /// Whether a binding returns `result`, [asked](Gen::asked): a struct
    /// a future resolves to is read once awaited.
    pub(crate) fn returns(
        &self,
        result: &Type,
        cx: &Context<'_>,
        at: &At<'_>,
    ) -> Result<(), Unbound> {
        self.asked(|| {
            let read = match result {
                Type::Future(awaited, _) if self.crossed(awaited, cx, at)?.is_some() => awaited,
                result => result,
            };
            self.direct(read, cx, at, Pos::Ret).map(|_| ())
        })
    }
}

#[cfg(test)]
mod tests {
    use crate::{rust, warnings, GenerateOptions, PromiseReturns};

    const BASE: &str = "ir 1;\n\
        /// A point.\nstruct Point { x: f64; y: f64; label: str?; }\n\
        struct Segment { from: Point; to: Point; tags: arr<str>; \"line-width\": f64?!; }\n\
        class Canvas { new(); draw(p: Point): Point; path(): arr<Point>; segment(s: Segment?): Segment?; \
        measure(): future<Segment>; each(cb: fn(Point)); }";

    fn mono() -> GenerateOptions {
        GenerateOptions::new().experimental_generic_mono(true)
    }

    #[track_caller]
    fn has(out: &str, item: &str) {
        // Where `rustfmt` breaks a line is no part of what is asserted.
        let flat = |s: &str| s.split_whitespace().collect::<String>();
        assert!(flat(out).contains(&flat(item)), "no `{item}` in:\n{out}");
    }

    #[test]
    fn a_struct_is_a_rust_struct_beside_a_hidden_type_of_its_accessors() {
        for options in [GenerateOptions::new(), mono()] {
            let out = rust(BASE, &options);
            has(
                &out,
                "#[doc = \" A point.\"] #[derive(Clone, Debug, Default)] \
                 pub struct Point { pub x: f64, pub y: f64, pub label: Option<String>, }",
            );
            has(
                &out,
                "#[doc(hidden)] \
                 # [wasm_bindgen (extends = Object , is_type_of = JsValue :: is_object)] \
                 #[derive(Debug, Clone, PartialEq, Eq)] pub type __Point; \
                 #[wasm_bindgen(method, getter, js_name = \"x\")] fn get_x(this: &__Point) -> f64; \
                 #[wasm_bindgen(method, setter, js_name = \"x\")] fn set_x(this: &__Point, val: f64);",
            );
            has(
                &out,
                "#[wasm_bindgen(method, getter, js_name = \"label\")] \
                 fn get_label(this: &__Point) -> Option<String>; \
                 #[wasm_bindgen(method, setter, js_name = \"label\")] \
                 fn set_label(this: &__Point, val: &str);",
            );
            // Each field is written in the order declared, an absent one
            // not at all, and read once.
            has(
                &out,
                "impl Point { #[doc(hidden)] pub fn __to_js(&self) -> __Point { \
                 let js: __Point = ::wasm_bindgen::JsCast::unchecked_into(::js_sys::Object::new()); \
                 js.set_x(self.x); js.set_y(self.y); \
                 if let Some(v) = &self.label { js.set_label(v); } js } \
                 #[doc(hidden)] pub fn __from_js(js: &__Point) -> Point { \
                 Point { x: js.get_x(), y: js.get_y(), label: js.get_label(), } } }",
            );
        }
    }

    #[test]
    fn a_field_of_a_struct_crosses_as_that_struct_s_object() {
        for options in [GenerateOptions::new(), mono()] {
            let out = rust(BASE, &options);
            has(
                &out,
                "pub from: Point, pub to: Point, pub tags: Vec<String>,",
            );
            has(&out, "fn get_from(this: &__Segment) -> __Point;");
            has(&out, "fn set_from(this: &__Segment, val: &__Point);");
            has(&out, "fn set_tags(this: &__Segment, val: &[String]);");
            has(
                &out,
                "js.set_from(&Point::__to_js(&self.from)); js.set_to(&Point::__to_js(&self.to)); \
                 js.set_tags(&self.tags);",
            );
            has(
                &out,
                "from: Point::__from_js(&js.get_from()), to: Point::__from_js(&js.get_to()), \
                 tags: js.get_tags(), line_width: js.get_line_width(),",
            );
        }
    }

    #[test]
    fn a_field_is_written_as_the_empty_it_holds() {
        let ir = "ir 1;\nclass K {}\nstruct Point { x: f64; }\n\
                  struct S { a: f64?; b: K!; c: f64?!; d: Any; e: arr<Point>?; }";
        let out = rust(ir, &GenerateOptions::new());
        has(
            &out,
            "pub struct S { pub a: Option<f64>, pub b: Option<K>, pub c: Option<Nullable<f64>>, \
             pub d: JsValue, pub e: Option<Vec<Point>>, }",
        );
        has(&out, "if let Some(v) = &self.a { js.set_a(*v); }");
        // A `null` is written through a setter of any value.
        has(
            &out,
            "#[wasm_bindgen(method, setter, js_name = \"b\")] \
             fn null_b(this: &__S, val: &::wasm_bindgen::JsValue);",
        );
        has(
            &out,
            "match &self.b { Some(v) => js.set_b(v), \
             None => js.null_b(&::wasm_bindgen::JsValue::NULL), }",
        );
        has(
            &out,
            "match &self.c { Some(Nullable::Value(v)) => js.set_c(*v), \
             Some(Nullable::Null) => js.null_c(&::wasm_bindgen::JsValue::NULL), None => {} }",
        );
        // A value that is its own `undefined` is no property then either.
        has(&out, "if !self.d.is_undefined() { js.set_d(&self.d); }");
        has(&out, "fn get_e(this: &__S) -> Option<Vec<__Point>>;");
        has(
            &out,
            "if let Some(v) = &self.e { \
             js.set_e(&v.iter().map(Point::__to_js).collect::<Vec<_>>()); }",
        );
        has(
            &out,
            "e: js.get_e().map(|v| v.iter().map(Point::__from_js).collect()),",
        );
        let out = rust(ir, &mono());
        has(&out, "pub c: Nullable<Option<f64>>,");
        has(
            &out,
            "match &self.c { Nullable::Value(Some(v)) => js.set_c(*v), Nullable::Value(None) => {} \
             Nullable::Null => js.null_c(&::wasm_bindgen::JsValue::NULL), }",
        );
    }

    #[test]
    fn a_field_is_named_as_a_getter_of_its_property_is() {
        let ir = "ir 1;\nstruct S { \"as\": f64; \"type\": str; \"a-b\": f64; a_b: f64; \
                  \"self\": f64; fooBar: i32; }";
        let out = rust(ir, &GenerateOptions::new());
        has(
            &out,
            "pub struct S { pub as_: f64, pub type_: String, pub a_b: f64, pub a_b_2: f64, \
             pub self_: f64, pub foo_bar: i32, }",
        );
        // The property is the IR's name, whatever Rust calls the field.
        has(
            &out,
            "#[wasm_bindgen(method, getter, js_name = \"a-b\")] fn get_a_b(this: &__S) -> f64;",
        );
        has(
            &out,
            "#[wasm_bindgen(method, setter, js_name = \"a_b\")] fn set_a_b_2(this: &__S, val: f64);",
        );
        has(&out, "js.set_type_(&self.type_);");
    }

    #[test]
    fn a_binding_that_names_a_struct_is_an_import_under_a_wrapper() {
        let out = rust(BASE, &GenerateOptions::new());
        has(
            &out,
            "#[wasm_bindgen(method, js_name = \"draw\")] fn __draw(this: &Canvas, p: &__Point) -> __Point;",
        );
        has(
            &out,
            "pub fn draw(&self, p: &Point) -> Point { \
             let v = self.__draw(&Point::__to_js(p)); Point::__from_js(&v) }",
        );
        has(&out, "fn __path(this: &Canvas) -> Vec<__Point>;");
        has(
            &out,
            "pub fn path(&self) -> Vec<Point> { \
             let v = self.__path(); v.iter().map(Point::__from_js).collect() }",
        );
        has(
            &out,
            "fn __segment(this: &Canvas, s: Option<&__Segment>) -> Option<__Segment>;",
        );
        has(
            &out,
            "pub fn segment(&self, s: Option<&Segment>) -> Option<Segment> { \
             let v = self.__segment(s.map(Segment::__to_js).as_ref()); \
             v.map(|v| Segment::__from_js(&v)) }",
        );
        // The promise resolves to the object: only the awaited value is
        // converted, so there is no `_promise` form.
        has(
            &out,
            "#[wasm_bindgen(method, catch, js_name = \"measure\")] \
             async fn __measure(this: &Canvas) -> Result<__Segment, JsValue>;",
        );
        has(
            &out,
            "pub async fn measure(&self) -> Result<Segment, JsValue> { \
             self.__measure().await.map(|v| Segment::__from_js(&v)) }",
        );
        assert!(!out.contains("measure_promise"), "{out}");
        assert!(!out.contains("each"), "{out}");
        for options in [GenerateOptions::new(), mono()] {
            assert_eq!(
                warnings(BASE, &options),
                "`Canvas.each`: no binding for the struct `Point` where no wrapper converts it; skipped"
            );
        }
    }

    #[test]
    fn a_binding_that_throws_converts_what_it_catches() {
        let ir = "ir 1;\nstruct Point { x: f64; }\n\
                  class K { new(p: Point) throws; move(p: Point): Point throws; put(p: Point) throws; \
                  later(p: Point): future<arr<Point>> throws; static make(): Point throws; \
                  static get zero(): Point; get at(): Point throws; set at(p: Point) throws; }\n\
                  mid(a: Point, b: Point?): Point throws;\nget unit(): Point throws;\n\
                  set unit(p: Point) throws;\nfar(a: Point): Point;";
        for options in [GenerateOptions::new(), mono()] {
            let out = rust(ir, &options);
            has(
                &out,
                "#[wasm_bindgen(constructor, catch)] fn __new(p: &__Point) -> Result<K, JsValue>;",
            );
            has(
                &out,
                "pub fn new(p: &Point) -> Result<K, JsValue> { Self::__new(&Point::__to_js(p)) }",
            );
            // The one binding catches, and what it returns is converted.
            has(
                &out,
                "#[wasm_bindgen(method, catch, js_name = \"move\")] \
                 fn __move_(this: &K, p: &__Point) -> Result<__Point, JsValue>;",
            );
            has(
                &out,
                "pub fn move_(&self, p: &Point) -> Result<Point, JsValue> { \
                 self.__move_(&Point::__to_js(p)).map(|v| Point::__from_js(&v)) }",
            );
            assert!(!out.contains("try_"), "{out}");
            has(
                &out,
                "pub fn put(&self, p: &Point) -> Result<(), JsValue> { self.__put(&Point::__to_js(p)) }",
            );
            has(
                &out,
                "pub async fn later(&self, p: &Point) -> Result<Vec<Point>, JsValue> { \
                 self.__later(&Point::__to_js(p)) .await .map(|v| v.iter().map(Point::__from_js).collect()) }",
            );
            has(
                &out,
                "pub fn make() -> Result<Point, JsValue> { Self::__make().map(|v| Point::__from_js(&v)) }",
            );
            has(
                &out,
                "pub fn zero() -> Point { let v = Self::__zero(); Point::__from_js(&v) }",
            );
            has(
                &out,
                "#[wasm_bindgen(method, getter, catch, js_name = \"at\")] \
                 fn __at(this: &K) -> Result<__Point, JsValue>;",
            );
            has(
                &out,
                "pub fn at(&self) -> Result<Point, JsValue> { self.__at().map(|v| Point::__from_js(&v)) }",
            );
            has(
                &out,
                "#[wasm_bindgen(method, setter, catch, js_name = \"at\")] \
                 fn __set_at(this: &K, val: &__Point) -> Result<(), JsValue>;",
            );
            has(
                &out,
                "pub fn set_at(&self, val: &Point) -> Result<(), JsValue> { \
                 self.__set_at(&Point::__to_js(val)) }",
            );
            has(
                &out,
                "#[wasm_bindgen(catch, js_name = \"mid\")] \
                 fn __mid(a: &__Point, b: Option<&__Point>) -> Result<__Point, JsValue>;",
            );
            has(
                &out,
                "pub fn mid(a: &Point, b: Option<&Point>) -> Result<Point, JsValue> { \
                 __mid(&Point::__to_js(a), b.map(Point::__to_js).as_ref()).map(|v| Point::__from_js(&v)) }",
            );
            has(
                &out,
                "pub fn unit() -> Result<Point, JsValue> { __unit().map(|v| Point::__from_js(&v)) }",
            );
            has(
                &out,
                "pub fn set_unit(val: &Point) -> Result<(), JsValue> { __set_unit(&Point::__to_js(val)) }",
            );
            has(
                &out,
                "pub fn far(a: &Point) -> Point { let v = __far(&Point::__to_js(a)); Point::__from_js(&v) }",
            );
        }
        // Unawaited, the promise would be of the object.
        let promise = GenerateOptions::new().promise_returns(PromiseReturns::Promise);
        assert_eq!(
            warnings(ir, &promise),
            "`K.later`: no binding for a promise of a struct, which only an `async fn` reads; skipped"
        );
    }

    #[test]
    fn a_binding_that_throws_fails_with_the_error_its_import_states() {
        let ir = "ir 1;\nstruct Point { x: f64; }\n\
                  enum RangeErr { @js(instance = RangeError) RangeError(Str); @fallback Error(Str); }\n\
                  enum Loose { A(f64); B(str); }\n\
                  class K { move(p: Point): Point throws; typed(p: Point): Point throws RangeErr; \
                  later(): future<Point, RangeErr>; get at(): Point throws RangeErr; \
                  lost(): future<Point> throws Loose; }";
        let plain = "pub fn move_(&self, p: &Point) -> Result<Point, JsValue> {";
        let typed = "pub fn typed(&self, p: &Point) -> Result<Point, RangeError> { \
                     self.__typed(&Point::__to_js(p)).map(|v| Point::__from_js(&v)) }";
        for options in [GenerateOptions::new(), mono()] {
            let out = rust(ir, &options);
            has(&out, plain);
            has(
                &out,
                "fn __typed(this: &K, p: &__Point) -> Result<__Point, RangeError>;",
            );
            has(&out, typed);
            has(
                &out,
                "pub async fn later(&self) -> Result<Point, RangeError> { \
                 self.__later().await.map(|v| Point::__from_js(&v)) }",
            );
            has(
                &out,
                "pub fn at(&self) -> Result<Point, RangeError> { self.__at().map(|v| Point::__from_js(&v)) }",
            );
            // The result is read once awaited: the `throws` is what has
            // no binding.
            assert_eq!(
                warnings(ir, &options),
                "`K.lost`: no binding for `throws Loose`, which isn't a throws enum; skipped"
            );
        }
        let out = rust(ir, &GenerateOptions::new().errors_as_error(true));
        has(
            &out,
            "pub fn move_(&self, p: &Point) -> Result<Point, ::js_sys::Error> {",
        );
        has(&out, typed);
        let out = rust(ir, &GenerateOptions::new().error_type("crate::Caught"));
        has(
            &out,
            "fn __move_(this: &K, p: &__Point) -> Result<__Point, crate::Caught>;",
        );
        has(
            &out,
            "pub fn move_(&self, p: &Point) -> Result<Point, crate::Caught> {",
        );
        let out = rust(ir, &GenerateOptions::new().error_enum("AppError"));
        has(&out, plain);
        has(&out, &typed.replace("RangeError", "AppError"));
        has(
            &out,
            "pub async fn later(&self) -> Result<Point, AppError> {",
        );
    }

    #[test]
    fn a_list_and_a_rest_of_structs_are_slices() {
        let ir = "ir 1;\nstruct Point { x: f64; }\n\
                  class K { many(ps: arr<Point>?): arr<Point>?; rest(...ps: arr<Point>); }";
        let out = rust(ir, &GenerateOptions::new());
        has(
            &out,
            "fn __many(this: &K, ps: Option<&[__Point]>) -> Option<Vec<__Point>>;",
        );
        has(
            &out,
            "pub fn many(&self, ps: Option<&[Point]>) -> Option<Vec<Point>> { \
             let v = self.__many( ps.map(|v| v.iter().map(Point::__to_js).collect::<Vec<_>>()) .as_deref(), ); \
             v.map(|v| v.iter().map(Point::__from_js).collect()) }",
        );
        // A `null` in its place is a binding of its own.
        let nulled = rust(
            "ir 1;\nstruct Point { x: f64; }\nclass K { many(ps: arr<Point>!): Point!; }",
            &GenerateOptions::new(),
        );
        has(
            &nulled,
            "fn __many(this: &K, ps: &[__Point]) -> Option<__Point>;",
        );
        has(
            &nulled,
            "pub fn many_with_null(&self) -> Option<Point> { \
             let v = self.__many_with_null(&::wasm_bindgen::JsValue::NULL); \
             v.map(|v| Point::__from_js(&v)) }",
        );
        // A rest of the released ABI is of any values.
        has(
            &out,
            "#[wasm_bindgen(method, variadic, js_name = \"rest\")] fn __rest(this: &K, ps: &[JsValue]);",
        );
        has(
            &out,
            "pub fn rest(&self, ps: &[Point]) { self.__rest( &ps.iter() \
             .map(|v| ::wasm_bindgen::JsValue::from(Point::__to_js(v))) .collect::<Vec<_>>(), ) }",
        );
        let out = rust(ir, &mono());
        has(&out, "fn __rest(this: &K, ps: &[__Point]);");
        has(
            &out,
            "pub fn rest(&self, ps: &[Point]) { \
             self.__rest(&ps.iter().map(Point::__to_js).collect::<Vec<_>>()) }",
        );
    }

    #[test]
    fn a_struct_where_no_wrapper_converts_it_is_skipped() {
        let ir = "ir 1;\nstruct Point { x: f64; }\ninterface Box<T> { get value(): T; }\n\
                  enum E { P(Point); N(f64); }\n\
                  class K { cb(f: fn(Point)); ret(f: fn() -> Point); map(m: Map<str, Point>); \
                  boxed(): Box<Point>; tup(t: (Point, f64)); inner(a: arr<Point?>); \
                  nested(a: arr<arr<Point>>); prom(p: future<Point>); get later(): future<Point>; \
                  arm(e: E); fine(p: Point); }";
        for options in [GenerateOptions::new(), mono()] {
            let skipped = |of: &str| {
                format!(
                    "`K.{of}`: no binding for the struct `Point` where no wrapper converts it; skipped"
                )
            };
            let all = [
                "cb",
                "ret",
                "map",
                "boxed",
                "tup",
                "inner",
                "nested",
                "prom",
                "later` (Get)",
            ];
            let all: Vec<String> = all
                .iter()
                .map(|of| skipped(of).replace("` (Get)`:", "` (Get):"))
                .collect();
            assert_eq!(warnings(ir, &options), all.join("\n"));
            let out = rust(ir, &options);
            has(&out, "pub fn fine(&self, p: &Point)");
            // An enum with an arm of a struct is any value, as with any
            // arm no binding states.
            has(&out, "pub fn arm(this: &K, e: &JsValue);");
        }
    }

    #[test]
    fn a_struct_with_a_field_of_no_binding_has_none() {
        let ir = "ir 1;\nstruct Point { x: f64; }\nstruct Bad { m: Map<str, Point>; }\n\
                  struct Worse { b: Bad; }\nclass K { bad(b: Bad): Worse; fine(p: Point); }";
        for options in [GenerateOptions::new(), mono()] {
            assert_eq!(
                warnings(ir, &options),
                "`Bad`: no binding for the struct `Point` where no wrapper converts it, of its field `m`; skipped\n\
                 `Worse`: no binding for the struct `Bad`, which has no binding, of its field `b`; skipped\n\
                 `K.bad`: no binding for the struct `Bad`, which has no binding; skipped"
            );
            let out = rust(ir, &options);
            assert!(!out.contains("Bad") && !out.contains("Worse"), "{out}");
            has(&out, "pub fn fine(&self, p: &Point)");
        }
    }

    #[test]
    fn a_struct_of_a_namespace_is_named_by_its_path() {
        let ir = "ir 1;\nstruct Point { x: f64; }\n\
                  namespace NS { struct Q { p: .Point; } h(q: Q): Q; }\nk(q: NS.Q): NS.Q;";
        for options in [GenerateOptions::new(), mono()] {
            let out = rust(ir, &options);
            has(&out, "pub struct Q { pub p: super::Point, }");
            has(&out, "fn set_p(this: &__Q, val: &super::__Point);");
            has(&out, "js.set_p(&super::Point::__to_js(&self.p));");
            has(
                &out,
                "pub fn h(q: &Q) -> Q { let v = __h(&Q::__to_js(q)); Q::__from_js(&v) }",
            );
            has(&out, "fn __k(q: &ns::__Q) -> ns::__Q;");
            has(
                &out,
                "pub fn k(q: &ns::Q) -> ns::Q { let v = __k(&ns::Q::__to_js(q)); ns::Q::__from_js(&v) }",
            );
        }
    }

    #[test]
    fn a_struct_of_another_crate_is_converted_by_that_crate() {
        let ir = "ir 1;\nmodule \"x:geo\" { struct Point { x: f64; } export { Point }; }\n\
                  struct Local { p: \"x:geo\".Point; }\nclass K { a(p: \"x:geo\".Point): Local; }";
        let ir = ts_gen_abi::text::parse(ir).expect("the IR parses");
        let externals = |map: &mut crate::externals::ExternalMap| map.add_mappings("x:geo=geo_sys");
        let (out, diagnostics) =
            crate::generate_from_ir(ir, None, externals, &GenerateOptions::new()).unwrap();
        assert!(
            diagnostics.warnings.is_empty(),
            "{:?}",
            diagnostics.warnings
        );
        assert!(!out.contains("pub struct Point"), "{out}");
        has(&out, "pub struct Local { pub p: geo_sys::Point, }");
        has(&out, "fn get_p(this: &__Local) -> geo_sys::__Point;");
        has(&out, "js.set_p(&geo_sys::Point::__to_js(&self.p));");
        has(&out, "fn __a(this: &K, p: &geo_sys::__Point) -> __Local;");
        has(
            &out,
            "pub fn a(&self, p: &geo_sys::Point) -> Local { \
             let v = self.__a(&geo_sys::Point::__to_js(p)); Local::__from_js(&v) }",
        );
    }

    #[test]
    fn an_alias_of_a_struct_is_the_struct() {
        let ir = "ir 1;\nstruct Point { x: f64; }\ntype P = Point;\ntype Ps = arr<Point>?;\n\
                  class K { al(p: P): Ps; }";
        for options in [GenerateOptions::new(), mono()] {
            assert_eq!(warnings(ir, &options), "");
            let out = rust(ir, &options);
            has(&out, "pub type P = Point;");
            has(&out, "pub type Ps = Option<Vec<Point>>;");
            has(
                &out,
                "fn __al(this: &K, p: &__Point) -> Option<Vec<__Point>>;",
            );
            has(
                &out,
                "pub fn al(&self, p: &Point) -> Option<Vec<Point>> { \
                 let v = self.__al(&Point::__to_js(p)); \
                 v.map(|v| v.iter().map(Point::__from_js).collect()) }",
            );
        }
    }

    #[test]
    fn an_enum_that_only_a_field_names_is_declared() {
        let ir = "ir 1;\nenum Shape { Flag(bool); Size(f64); }\nstruct Holder { shape: Shape?; }\n\
                  use(h: Holder);";
        for options in [GenerateOptions::new(), mono()] {
            let out = rust(ir, &options);
            has(&out, "pub struct Holder { pub shape: Option<Shape>, }");
            has(&out, "pub enum Shape {");
        }
    }

    #[test]
    fn a_struct_states_its_docs_its_deprecation_and_its_features() {
        let ir = "ir 1;\n@feature(\"geo\") struct Point { x: f64; \
                  /// Up.\n@deprecated(\"use x\") y: f64; @feature(\"labels\") label: str?; }\n\
                  @deprecated(\"gone\") struct Segment { from: Point; }\n\
                  class K { draw(p: Point): Point; cut(s: Segment); }";
        let out = rust(ir, &GenerateOptions::new().features(true));
        // A struct is whole only with every field, so it has their
        // features, as its object and what converts it do.
        has(
            &out,
            "#[cfg(all(feature = \"geo\", feature = \"labels\"))] \
             #[doc = \" *This API requires the crate features `geo` and `labels`.*\"] \
             #[derive(Clone, Debug, Default)] pub struct Point { pub x: f64, \
             #[doc = \" Up.\"] #[deprecated(note = \"use x\")] pub y: f64, pub label: Option<String>, }",
        );
        has(
            &out,
            "#[cfg(all(feature = \"geo\", feature = \"labels\"))] #[wasm_bindgen] extern \"C\" { \
             #[doc(hidden)]",
        );
        has(
            &out,
            "#[cfg(all(feature = \"geo\", feature = \"labels\"))] impl Point {",
        );
        has(
            &out,
            "#[allow(deprecated)] pub fn __to_js(&self) -> __Point {",
        );
        has(
            &out,
            "#[deprecated(note = \"gone\")] #[derive(Clone, Debug, Default)] pub struct Segment {",
        );
        // What names it is gated with it.
        has(
            &out,
            "#[cfg(all(feature = \"geo\", feature = \"labels\"))] \
             #[doc = \" *This API requires the crate features `geo` and `labels`.*\"] \
             pub fn draw(&self, p: &Point) -> Point {",
        );
        has(
            &out,
            "#[allow(deprecated)] pub fn cut(&self, s: &Segment) {",
        );
    }

    #[test]
    fn a_dictionary_takes_a_struct_through_its_setter() {
        let ir = "ir 1;\nstruct Point { x: f64; }\n\
                  interface Opts { @js(object = { p = p }) new(p: Point); get p(): Point; set p(v: Point); }";
        for options in [GenerateOptions::new(), mono()] {
            assert_eq!(warnings(ir, &options), "");
            let out = rust(ir, &options);
            has(
                &out,
                "pub fn p(&self) -> Point { let v = self.__p(); Point::__from_js(&v) }",
            );
            has(
                &out,
                "pub fn set_p(&self, val: &Point) { self.__set_p(&Point::__to_js(val)) }",
            );
            has(&out, "pub fn new(p: &Point) -> Opts {");
        }
    }

    #[test]
    fn a_field_of_a_copy_type_is_passed_by_copy() {
        let ir = "ir 1;\nenum Cap { @js(\"butt\") Butt; @js(\"round\") Round; }\n\
                  struct S { cap: Cap; maybe: Cap?; nulled: Cap!; on: bool; }\nuse(s: S);";
        for options in [GenerateOptions::new(), mono()] {
            let out = rust(ir, &options);
            has(&out, "fn set_cap(this: &__S, val: Cap);");
            has(
                &out,
                "js.set_cap(self.cap); if let Some(v) = &self.maybe { js.set_maybe(*v); } \
                 match &self.nulled { Some(v) => js.set_nulled(*v), \
                 None => js.null_nulled(&::wasm_bindgen::JsValue::NULL), } js.set_on(self.on);",
            );
            assert!(!out.contains(".clone()"), "{out}");
        }
    }

    #[test]
    fn a_generic_callable_field_has_no_forwarder() {
        let ir =
            "ir 1; class Getter<T> { @js(call) call(key: str): T; } struct S { g: Getter<str>; }";
        let out = rust(ir, &GenerateOptions::new());
        assert!(!out.contains("pub fn g("), "{out}");
    }

    #[test]
    fn a_forwarder_names_types_from_the_structs_module() {
        let ir = "ir 1; namespace NS { struct Props { x: str; } struct Opts { props: NS.Props; } class Ev {} class Loop { @js(call) call(o: NS.Opts): NS.Ev; } struct Near { run: NS.Loop; } } struct Far { run: NS.Loop; }";
        let out = rust(ir, &GenerateOptions::new());
        for want in [
            "pub fn run(&self, o: impl Into<ns::Opts>) -> ns::Ev",
            "pub fn run(&self, o: impl Into<Opts>) -> Ev",
        ] {
            has(&out, want);
        }
    }

    #[test]
    fn callable_struct_fields_keep_case_and_forward_calls() {
        let ir = "ir 1;\n\
            struct Props { prefix: str?; count: f64?; }\n\
            struct Opts { props: Props; }\n\
            interface Stub { greet(name: str): str; }\n\
            interface Loopback extends Stub { @js(call) call(opts: Opts): Stub throws; }\n\
            struct Exports { Greeter: Loopback; Plain: Stub; }\n";
        let out = rust(ir, &GenerateOptions::new());
        has(
            &out,
            "#[derive(Clone, Debug, Default)] pub struct Props { pub prefix: Option<String>, pub count: Option<f64>, }",
        );
        has(&out, "impl From<Props> for Opts");
        has(&out, "impl From<&Props> for Opts");
        has(
            &out,
            "#[allow(non_snake_case)] #[derive(Clone, Debug)] pub struct Exports { pub Greeter: Loopback, pub Plain: Stub, }",
        );
        has(
            &out,
            "pub fn Greeter(&self, opts: impl Into<Opts>) -> Result<Stub, JsValue> { self.Greeter.call(&opts.into()) }",
        );
    }

    #[test]
    fn a_struct_is_numbered_among_the_types_of_its_module() {
        // No type cases to a name led by `__`, so the object's type, named
        // after its struct's, is no other's.
        let ir = "ir 1;\nclass URL { of(u: Url): Url; }\nstruct Url { x: f64; }\n\
                  class __Point {}\nstruct Point { x: f64; }\n\
                  namespace NS { class Pt {} struct PT { x: f64; } f(p: PT, q: Pt); }\n\
                  take(p: Point, q: __Point);";
        for options in [GenerateOptions::new(), mono()] {
            assert_eq!(warnings(ir, &options), "");
            let out = rust(ir, &options);
            has(&out, "pub type Url2;");
            has(&out, "pub struct Url { pub x: f64, }");
            has(&out, "fn __of(this: &Url2, u: &__Url) -> __Url;");
            has(&out, "pub type Point2;");
            has(&out, "pub type __Point;");
            has(&out, "fn __take(p: &__Point, q: &Point2);");
            has(&out, "pub fn take(p: &Point, q: &Point2) {");
            has(&out, "pub struct Pt2 { pub x: f64, }");
            has(&out, "pub type __Pt2;");
            has(&out, "pub fn f(p: &Pt2, q: &Pt) {");
        }
    }

    #[test]
    fn a_struct_binds_beside_a_type_interface() {
        let ir = "ir 1;\nstruct Point { x: f64; }\nclass Event {}\n\
                  type interface Events { get move(): Event; get at(): Point; }\n\
                  class K { on<T in keyof Events>(type: T, handler: fn(Events[T] = Any)); \
                  hit<T in keyof Events>(type: T, at: Point): Point throws; }";
        for options in [GenerateOptions::new(), mono()] {
            assert_eq!(warnings(ir, &options), "");
            let out = rust(ir, &options);
            has(&out, "pub struct Point { pub x: f64, }");
            has(&out, "pub type Events;");
            has(&out, "pub fn on_typed<K: MapKey<Events>>(");
            // A property that is a struct is no handle, so it has no marker.
            has(&out, "impl MapKey<Events> for Move {");
            assert!(!out.contains("for At"), "{out}");
            // A binding its wrapper converts has no twin.
            has(&out, "-> Result<Point, JsValue> {");
            assert!(!out.contains("hit_typed"), "{out}");
        }
    }
}
