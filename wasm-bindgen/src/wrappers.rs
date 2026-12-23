//! A binding as its import and, where no extern signature states the
//! call, the wrapper it is called through.
//!
//! The extern ABI has no type for a constant: the `null` of a `T!`, a
//! literal of the call. A binding that passes one imports the call
//! privately as `__<name>`, with a parameter where the constant goes, and
//! a `pub fn` of the public name passes it (CONVENTIONS.md, "Inline
//! wrappers"). The callable layer describes the binding once, as a
//! [`Function`] over [`Slot`]s, and [`binding`] emits both.

use proc_macro2::TokenStream;
use quote::{format_ident, quote};
use ts_gen_abi::ir::Literal;

use crate::names::{fn_ident, ident};
use crate::naming::{rustify, Kind};

/// One parameter of an import.
#[derive(Clone)]
pub(crate) struct Slot {
    pub name: syn::Ident,
    pub ty: TokenStream,
    /// An attribute of the import's parameter: its slice mode.
    pub attr: Option<TokenStream>,
    /// The receiver, `this`.
    pub receiver: bool,
    /// What the wrapper passes here, where the caller gives nothing.
    pub constant: Option<Constant>,
    /// The fields the wrapper sets on the object it passes here.
    pub fill: Option<Fill>,
    /// What the wrapper takes here and converts.
    pub converted: Option<Converted>,
}

/// A parameter the wrapper takes as another type than its import's: a
/// struct, whose import takes the JS object.
#[derive(Clone)]
pub(crate) struct Converted {
    /// The wrapper's own parameter.
    pub ty: TokenStream,
    /// What it passes the import, of that parameter.
    pub value: TokenStream,
}

/// The literal each field of a dictionary is set to before the call, on
/// a copy of the caller's: the caller's own is never written.
#[derive(Clone)]
pub(crate) struct Fill {
    /// The wrapper makes the object, and its caller gives none.
    pub made: bool,
    pub fields: Vec<(String, Literal)>,
}

/// A value a wrapper passes in place of a parameter of its own.
#[derive(Clone)]
pub(crate) struct Constant {
    pub value: TokenStream,
    /// A literal of the call, rather than the `null` of a parameter.
    pub literal: bool,
}

impl Slot {
    /// The receiver of a method of the type `path`.
    pub(crate) fn this(path: &TokenStream) -> Slot {
        Slot {
            name: format_ident!("this"),
            ty: quote! { &#path },
            attr: None,
            receiver: true,
            constant: None,
            fill: None,
            converted: None,
        }
    }

    /// The parameter `name` of the IR, of the Rust type `ty`.
    pub(crate) fn param(name: &str, ty: TokenStream, attr: Option<TokenStream>) -> Slot {
        Slot {
            name: ident(&rustify(Kind::Value, name)),
            ty,
            attr,
            receiver: false,
            constant: None,
            fill: None,
            converted: None,
        }
    }

    /// The dictionary `name`, of the type `ty`, passed with `fill` set.
    pub(crate) fn filled(name: &str, ty: TokenStream, fill: Fill) -> Slot {
        Slot {
            fill: Some(fill),
            ..Slot::param(name, ty, None)
        }
    }

    /// `undefined`, passed where the import's parameter `name` is.
    pub(crate) fn undefined(name: &str) -> Slot {
        Slot {
            constant: Some(Constant {
                value: quote! { &::wasm_bindgen::JsValue::UNDEFINED },
                literal: false,
            }),
            ..Slot::param(name, quote! { &::wasm_bindgen::JsValue }, None)
        }
    }

    /// The constant `value`, passed where the import's parameter `name`
    /// is: `null` as the `JsValue` it is, a literal as its primitive.
    pub(crate) fn constant(name: &str, value: &Literal) -> Slot {
        let (ty, passed) = match value {
            Literal::Null => (
                quote! { &::wasm_bindgen::JsValue },
                quote! { &::wasm_bindgen::JsValue::NULL },
            ),
            Literal::Str(s) => (quote! { &str }, quote! { #s }),
            Literal::Int(n) => {
                let n = proc_macro2::Literal::f64_unsuffixed(*n as f64);
                (quote! { f64 }, quote! { #n })
            }
            Literal::Float(n) => {
                let n = proc_macro2::Literal::f64_unsuffixed(n.0);
                (quote! { f64 }, quote! { #n })
            }
            Literal::Bool(b) => (quote! { bool }, quote! { #b }),
        };
        Slot {
            constant: Some(Constant {
                value: passed,
                literal: *value != Literal::Null,
            }),
            ..Slot::param(name, ty, None)
        }
    }
}

/// How a wrapper reaches its import.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Call {
    /// `self.__name(..)`, in an `impl` of the type.
    Method,
    /// `Self::__name(..)`: a static or a constructor.
    Static,
    /// `__name(..)`: a free function, beside its block.
    Free,
    /// `Reflect.apply(self, undefined, Array.of(..))` in an `impl` of the type (`@js(call)`).
    Apply,
}

/// One binding of a callable, about to be printed.
pub(crate) struct Function<'f> {
    pub doc: &'f TokenStream,
    /// The `cfg` the binding is under, if any.
    pub cfg: &'f TokenStream,
    /// The arguments of `#[wasm_bindgen(..)]`, the JS name included.
    pub attrs: Vec<TokenStream>,
    /// The public name.
    pub name: &'f str,
    pub generics: TokenStream,
    /// The type parameters a wrapper declares: the import's, less those
    /// its `impl` does.
    pub wrapper_generics: TokenStream,
    pub bounds: TokenStream,
    pub slots: &'f [Slot],
    pub ret: Option<TokenStream>,
    pub asyncness: bool,
    /// Neither the import nor its wrapper is `pub`.
    pub private: bool,
    pub call: Call,
    pub mono: bool,
    pub read: Option<Read>,
}

/// How a wrapper reads what its import returns.
pub(crate) struct Read {
    /// What the wrapper returns, in place of the import's return.
    pub ret: TokenStream,
    /// The value read, as an expression over the import's, `v`.
    pub value: TokenStream,
    /// The import returns a `Result` of what is read.
    pub caught: bool,
}

/// What [`binding`] emits.
pub(crate) struct Binding {
    /// The item of the extern block.
    pub import: TokenStream,
    pub wrapper: Option<Wrapper>,
}

/// A `pub fn` over a private import.
pub(crate) struct Wrapper {
    pub item: TokenStream,
    /// It passes a literal: these wrappers stand in an `impl` of their
    /// own, after the `null` ones.
    pub literal: bool,
    /// Whether it stands in the `impl` over the type's parameters, as a
    /// method does and a static naming one.
    pub generic: bool,
    /// The type a static returning its own over other arguments is
    /// declared on, under the parameters that names: its `impl`.
    pub on: Option<TokenStream>,
    /// What a keyed twin emitted adds to the output beside itself.
    pub keyed: Vec<crate::keyed::Over>,
    /// The JS callable a keyed twin is of: the twins of each stand in an
    /// `impl` of their own, after the others.
    pub twin_of: Option<String>,
}

impl Binding {
    /// An item of the extern block with no wrapper.
    pub(crate) fn import(import: TokenStream) -> Binding {
        Binding {
            import,
            wrapper: None,
        }
    }
}

impl<'f> Function<'f> {
    /// Whether the binding is called through a wrapper.
    pub(crate) fn wrapped(slots: &[Slot]) -> bool {
        let wrapped = |s: &Slot| s.constant.is_some() || s.fill.is_some() || s.converted.is_some();
        slots.iter().any(wrapped)
    }
}

/// The import of `f`, and its wrapper where it passes a constant or
/// reads the result. The import is then private, `__<name>`, and the
/// wrapper takes the doc.
pub(crate) fn binding(f: Function<'_>, generic: bool) -> Binding {
    let Function {
        doc, cfg, attrs, ..
    } = &f;
    let apply = f.call == Call::Apply;
    let wrapped = apply || Function::wrapped(f.slots) || f.read.is_some();
    let name = fn_ident(f.name);
    let import = match wrapped {
        true => format_ident!("__{}", name),
        false => name.clone(),
    };
    let (generics, bounds, wrapper_generics) = (&f.generics, &f.bounds, &f.wrapper_generics);
    let asyncness = f.asyncness.then(|| quote! { async });
    let ret = f.ret.as_ref().map(|r| quote! { -> #r });
    let attr = (!attrs.is_empty()).then(|| quote! { #[wasm_bindgen(#(#attrs),*)] });
    let params = f.slots.iter().map(|Slot { name, ty, attr, .. }| {
        quote! { #attr #name: #ty }
    });
    let public = (!f.private).then(|| quote! { pub });
    let (doc_import, vis) = match wrapped {
        true => (None, None),
        false => (Some(doc), public.clone()),
    };
    let item = if apply {
        quote! {}
    } else {
        quote! {
            #cfg
            #doc_import
            #attr
            #vis #asyncness fn #import #generics (#(#params),*) #ret #bounds;
        }
    };
    if !wrapped {
        return Binding {
            import: item,
            wrapper: None,
        };
    }
    let receiver = matches!(f.call, Call::Method | Call::Apply).then(|| quote! { &self, });
    let made = |s: &Slot| s.fill.as_ref().is_some_and(|f| f.made);
    let given = f
        .slots
        .iter()
        .filter(|s| !s.receiver && s.constant.is_none() && !made(s));
    let params = given.map(|s| {
        let name = &s.name;
        let ty = s.converted.as_ref().map_or(&s.ty, |c| &c.ty);
        quote! { #name: #ty }
    });
    let args: Vec<TokenStream> = f
        .slots
        .iter()
        .filter(|s| !s.receiver)
        .map(|s| match &s.constant {
            Some(c) => c.value.clone(),
            None => {
                let name = &s.name;
                match (&s.fill, &s.converted) {
                    (Some(_), _) => quote! { ::wasm_bindgen::JsCast::unchecked_ref(&#name) },
                    (None, Some(converted)) => converted.value.clone(),
                    (None, None) => quote! { #name },
                }
            }
        })
        .collect();
    let fills = f.slots.iter().filter_map(|s| {
        let (name, fill) = (&s.name, s.fill.as_ref()?);
        let object = match fill.made {
            true => quote! { let #name = ::js_sys::Object::new(); },
            false => quote! {
                let #name: ::js_sys::Object = ::js_sys::Object::assign(
                    &::js_sys::Object::new(),
                    ::wasm_bindgen::JsCast::unchecked_ref(#name),
                );
            },
        };
        let sets = fill.fields.iter().map(|(field, value)| {
            let value = match value {
                Literal::Str(s) => quote! { from_str(#s) },
                Literal::Int(n) => {
                    let n = proc_macro2::Literal::f64_unsuffixed(*n as f64);
                    quote! { from_f64(#n) }
                }
                Literal::Float(n) => {
                    let n = proc_macro2::Literal::f64_unsuffixed(n.0);
                    quote! { from_f64(#n) }
                }
                Literal::Bool(b) => quote! { from_bool(#b) },
                Literal::Null => quote! { NULL },
            };
            quote! {
                let _ = ::js_sys::Reflect::set_str(
                    &#name,
                    &::js_sys::JsString::from(#field),
                    &::wasm_bindgen::JsValue::#value,
                );
            }
        });
        Some(quote! { #object #(#sets)* })
    });
    let fills: Vec<TokenStream> = fills.collect();
    let awaited = f.asyncness.then(|| quote! { .await });
    let call = if apply {
        let has_attr = |k: &str| f.attrs.iter().any(|a| a.to_string().trim() == k);
        let catch_attr = has_attr("catch").then(|| quote! { , catch });
        let variadic_attr = has_attr("variadic").then(|| quote! { , variadic });
        let block_attr = match f.mono {
            true => quote! { #[wasm_bindgen(experimental_generic_mono)] },
            false => quote! { #[wasm_bindgen] },
        };
        let this_ty = f
            .slots
            .iter()
            .find(|s| s.receiver)
            .map(|s| s.ty.clone())
            .expect("`@js(call)` has a receiver");
        let non_recv: Vec<&Slot> = f.slots.iter().filter(|s| !s.receiver).collect();
        let arg_params = non_recv.iter().map(|Slot { name, ty, attr, .. }| {
            quote! { #attr #name: #ty }
        });
        if non_recv.is_empty() {
            quote! {
                #block_attr
                extern "C" {
                    #[wasm_bindgen(js_namespace = Reflect, js_name = apply #catch_attr)]
                    #asyncness fn __apply #generics (
                        target: #this_ty,
                        this_arg: &::wasm_bindgen::JsValue,
                        args: &::js_sys::Array,
                    ) #ret #bounds;
                }
                __apply(self, &::wasm_bindgen::JsValue::UNDEFINED, &::js_sys::Array::new()) #awaited
            }
        } else {
            quote! {
                #block_attr
                extern "C" {
                    #[wasm_bindgen(js_namespace = Array, js_name = of #variadic_attr)]
                    fn __args #generics (#(#arg_params),*) -> ::js_sys::Array #bounds;
                    #[wasm_bindgen(js_namespace = Reflect, js_name = apply #catch_attr)]
                    #asyncness fn __apply #generics (
                        target: #this_ty,
                        this_arg: &::wasm_bindgen::JsValue,
                        args: &::js_sys::Array,
                    ) #ret #bounds;
                }
                let __a = __args(#(#args),*);
                __apply(self, &::wasm_bindgen::JsValue::UNDEFINED, &__a) #awaited
            }
        }
    } else {
        let callee = match f.call {
            Call::Method => quote! { self.#import },
            Call::Static => quote! { Self::#import },
            Call::Free => quote! { #import },
            Call::Apply => unreachable!(),
        };
        quote! { #callee(#(#args),*) #awaited }
    };
    let (ret, body) = match &f.read {
        Some(Read { ret, value, caught }) => {
            let expr = if apply {
                quote! { { #call } }
            } else {
                call
            };
            (
                Some(quote! { -> #ret }),
                match caught {
                    true => quote! { #expr.map(|v| #value) },
                    false => quote! { let v = #expr; #value },
                },
            )
        }
        None => (ret, call),
    };
    let doc = f.doc;
    let literal = |s: &Slot| s.constant.as_ref().is_some_and(|c| c.literal) || s.fill.is_some();
    Binding {
        import: item,
        wrapper: Some(Wrapper {
            item: quote! {
                #cfg
                #doc
                #public #asyncness fn #name #wrapper_generics (#receiver #(#params),*) #ret #bounds {
                    #(#fills)*
                    #body
                }
            },
            literal: f.slots.iter().any(literal),
            generic,
            on: None,
            keyed: Vec::new(),
            twin_of: None,
        }),
    }
}

/// `second` in the block of `first`, their wrappers together.
pub(crate) fn beside(first: Binding, second: Binding) -> Binding {
    let (a, b) = (first.import, second.import);
    let wrapper = match (first.wrapper, second.wrapper) {
        (Some(a), Some(mut b)) => {
            let (first, second) = (a.item, &b.item);
            b.item = quote! { #first #second };
            b.keyed.splice(..0, a.keyed);
            Some(b)
        }
        (a, b) => a.or(b),
    };
    Binding {
        import: quote! { #a #b },
        wrapper,
    }
}

/// The wrappers of a type's members as `impl`s of it: over its type
/// parameters `generics` for `path`, and over none for the bare `ident`,
/// whichever the first of them is of first, those passing only `null`
/// before those passing a literal, and then the keyed twins of each
/// callable.
pub(crate) fn impls(
    wrappers: &[Wrapper],
    ident: &syn::Ident,
    path: &TokenStream,
    generics: &TokenStream,
) -> TokenStream {
    let mut out = Vec::new();
    let mut block = |items: Vec<&TokenStream>, generic: bool| {
        if !items.is_empty() {
            out.push(match generic {
                true => quote! { impl #generics #path { #(#items)* } },
                false => quote! { impl #ident { #(#items)* } },
            });
        }
    };
    for literal in [false, true] {
        let plain = |w: &&Wrapper| w.literal == literal && w.twin_of.is_none() && w.on.is_none();
        let first = wrappers.iter().find(plain).is_some_and(|w| w.generic);
        for generic in [first, !first] {
            let of = |w: &&Wrapper| plain(w) && w.generic == generic;
            block(
                wrappers.iter().filter(of).map(|w| &w.item).collect(),
                generic,
            );
        }
    }
    let twins = |w: &&Wrapper| w.twin_of.is_some() && w.on.is_none();
    let twins: Vec<&Wrapper> = wrappers.iter().filter(twins).collect();
    for of in twins.chunk_by(|a, b| a.twin_of == b.twin_of && a.generic == b.generic) {
        block(of.iter().map(|w| &w.item).collect(), of[0].generic);
    }
    let on = |w: &Wrapper| w.on.as_ref().map(ToString::to_string);
    let held: Vec<&Wrapper> = wrappers.iter().filter(|w| w.on.is_some()).collect();
    for of in held.chunk_by(|a, b| on(a) == on(b)) {
        let (on, items) = (&of[0].on, of.iter().map(|w| &w.item));
        out.push(quote! { impl #on { #(#items)* } });
    }
    quote! { #(#out)* }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn function<'f>(
        name: &'f str,
        slots: &'f [Slot],
        call: Call,
        none: &'f TokenStream,
    ) -> Function<'f> {
        Function {
            doc: none,
            cfg: none,
            attrs: vec![quote! { method }, quote! { js_name = "put" }],
            name,
            generics: quote! {},
            wrapper_generics: quote! {},
            bounds: quote! {},
            slots,
            ret: None,
            asyncness: false,
            private: false,
            call,
            mono: false,
            read: None,
        }
    }

    fn text(t: &TokenStream) -> String {
        t.to_string()
    }

    #[test]
    fn a_binding_of_parameters_alone_is_its_import() {
        let none = quote! {};
        let slots = [
            Slot::this(&quote! { Body }),
            Slot::param("theValue", quote! { &str }, None),
        ];
        let b = binding(function("put", &slots, Call::Method, &none), false);
        assert!(b.wrapper.is_none());
        let import = quote! {
            #[wasm_bindgen(method, js_name = "put")]
            pub fn put(this: &Body, the_value: &str);
        };
        assert_eq!(text(&b.import), text(&import));
    }

    #[test]
    fn a_null_is_passed_by_a_wrapper_over_a_private_import() {
        let none = quote! {};
        let slots = [
            Slot::this(&quote! { Body }),
            Slot::param(
                "key",
                quote! { &str },
                Some(quote! { #[wasm_bindgen(slice = "copy")] }),
            ),
            Slot::constant("value", &Literal::Null),
        ];
        let b = binding(
            function("put_with_null", &slots, Call::Method, &none),
            false,
        );
        let import = quote! {
            #[wasm_bindgen(method, js_name = "put")]
            fn __put_with_null(
                this: &Body,
                #[wasm_bindgen(slice = "copy")] key: &str,
                value: &::wasm_bindgen::JsValue
            );
        };
        assert_eq!(text(&b.import), text(&import));
        let wrapper = b.wrapper.unwrap();
        let item = quote! {
            pub fn put_with_null(&self, key: &str) {
                self.__put_with_null(key, &::wasm_bindgen::JsValue::NULL)
            }
        };
        assert_eq!(text(&wrapper.item), text(&item));
        assert!(!wrapper.literal);
    }

    #[test]
    fn a_literal_is_passed_as_its_primitive_and_awaited() {
        let none = quote! {};
        let doc = quote! { #[doc = " Reads."] };
        let slots = [
            Slot::param("key", quote! { &str }, None),
            Slot::constant("arg1", &Literal::Str("json".into())),
            Slot::constant("arg2", &Literal::Int(200)),
            Slot::constant("arg3", &Literal::Bool(true)),
        ];
        let f = Function {
            doc: &doc,
            ret: Some(quote! { Result<JsValue, JsValue> }),
            asyncness: true,
            ..function("get_json", &slots, Call::Static, &none)
        };
        let b = binding(f, true);
        let import = text(&b.import);
        assert!(!import.contains("doc"), "{import}");
        assert!(
            import.contains(
                "async fn __get_json (key : & str , arg1 : & str , arg2 : f64 , arg3 : bool)"
            ),
            "{import}"
        );
        let wrapper = b.wrapper.unwrap();
        let item = quote! {
            #[doc = " Reads."]
            pub async fn get_json(key: &str) -> Result<JsValue, JsValue> {
                Self::__get_json(key, "json", 200.0, true).await
            }
        };
        assert_eq!(text(&wrapper.item), text(&item));
        assert!(wrapper.literal && wrapper.generic);
    }

    #[test]
    fn a_free_function_calls_its_import_bare() {
        let none = quote! {};
        let slots = [Slot::constant("a", &Literal::Null)];
        let b = binding(function("p1_with_null", &slots, Call::Free, &none), false);
        let item = text(&b.wrapper.unwrap().item);
        assert!(
            item.contains(
                "pub fn p1_with_null () { __p1_with_null (& :: wasm_bindgen :: JsValue :: NULL) }"
            ),
            "{item}"
        );
    }

    #[test]
    fn wrappers_stand_in_an_impl_of_their_type() {
        let wrapper = |name: &str, literal, generic| Wrapper {
            item: {
                let name = format_ident!("{name}");
                quote! { fn #name() {} }
            },
            literal,
            generic,
            on: None,
            keyed: Vec::new(),
            twin_of: None,
        };
        let of = |wrappers: &[Wrapper]| {
            impls(
                wrappers,
                &format_ident!("Kv"),
                &quote! { Kv<K> },
                &quote! { <K: JsGeneric> },
            )
        };
        let wrappers = [
            wrapper("lit", true, true),
            wrapper("bare", false, false),
            wrapper("null", false, true),
        ];
        let expected = quote! {
            impl Kv { fn bare() {} }
            impl<K: JsGeneric> Kv<K> { fn null() {} }
            impl<K: JsGeneric> Kv<K> { fn lit() {} }
        };
        assert_eq!(text(&of(&wrappers)), text(&expected));
        // The `impl` of the first wrapper stands first.
        let wrappers = [wrapper("null", false, true), wrapper("bare", false, false)];
        let expected = quote! {
            impl<K: JsGeneric> Kv<K> { fn null() {} }
            impl Kv { fn bare() {} }
        };
        assert_eq!(text(&of(&wrappers)), text(&expected));
    }
}
