//! One IR member as its Rust bindings.
//!
//! A member is bound in forms: one per string variant of its result
//! (`_js_string`) and per way of reaching a promise (`async`, `_promise`).
//! A form of a member that throws catches, and returns a `Result`. Each
//! form is one extern function, which declares the type parameters its
//! signature names.

use proc_macro2::{TokenStream, TokenTree};
use quote::quote;
use ts_gen_abi::ir::{Indexing, JsEntry, MemberKind, Param, Path, Type, TypeParam};
use ts_gen_abi::resolve::{Context, Location};

use crate::buffers::Bytes;
use crate::calls::Fail;
use crate::generics::Signature;
use crate::names::{cased, fn_ident, js_namespace_attr, needs_js_name, At};
use crate::naming::Kind;
use crate::overloads::{Arg, Given, Variant};
use crate::scopes::Naming;
use crate::types::{Pos, Unbound};
use crate::wrappers::{self, Binding, Call, Slot};
use crate::{Gen, PromiseReturns};

/// What a member binds through.
pub(crate) enum Owner<'o> {
    /// A class or interface.
    Type {
        ident: &'o syn::Ident,
        /// The type with its parameters, `Foo<T>`.
        path: &'o TokenStream,
        tparams: &'o [TypeParam],
        /// Where the IR declares it.
        loc: &'o Location,
        /// The JS class, where the identifier doesn't spell it.
        js_class: Option<&'o str>,
        /// Its bindings are private: a dictionary's setters that only
        /// its factories call.
        private: bool,
    },
    /// The top level or a namespace.
    Free,
}

/// One extern function.
pub(crate) struct Function<'f> {
    attrs: Vec<TokenStream>,
    name: String,
    /// The JS name, where the binding needs one stated.
    js: Option<&'f str>,
    /// `this`, where it has one, then the JS arguments.
    pub(crate) params: &'f [Slot],
    /// The value returned, awaited or caught: none for `()`.
    pub(crate) value: Option<TokenStream>,
    /// The whole return type.
    ret: Option<TokenStream>,
    pub(crate) asyncness: bool,
    /// How what its wrapper computes before the call fails.
    fail: Fail,
}

impl Function<'_> {
    /// Whether the signature names the identifier `name`.
    pub(crate) fn names(&self, name: &str) -> bool {
        let types = self.params.iter().map(|s| &s.ty).chain(&self.ret);
        types.into_iter().any(|t| names(t, name))
    }
}

impl<'a> Gen<'a> {
    /// The bindings of `m`, named `name` in Rust. `cx` is where its types
    /// are written and `at` where the bindings are emitted.
    pub(crate) fn callable(
        &self,
        v: &Variant<'_>,
        owner: &Owner<'_>,
        cx: &Context<'_>,
        at: &At<'_>,
        naming: &Naming<'_>,
    ) -> Result<Vec<Binding>, Unbound> {
        // A binding stands beside the same one for the other memory.
        let mut out: Vec<Binding> = Vec::new();
        for (shared, cfg) in self.memories(&v.member.params) {
            let bindings = self.callable_for(v, owner, cx, at, naming, shared, &cfg)?;
            out = match out.is_empty() {
                true => bindings,
                false => {
                    let both = out.into_iter().zip(bindings);
                    both.map(|(a, b)| wrappers::beside(a, b)).collect()
                }
            };
        }
        Ok(out)
    }

    /// [`Gen::callable`] for a module whose memory is `shared` or not,
    /// each binding under `cfg`.
    #[allow(clippy::too_many_arguments)]
    fn callable_for(
        &self,
        v: &Variant<'_>,
        owner: &Owner<'_>,
        cx: &Context<'_>,
        at: &At<'_>,
        naming: &Naming<'_>,
        shared: bool,
        cfg: &TokenStream,
    ) -> Result<Vec<Binding>, Unbound> {
        let (m, name) = (v.member, v.name.as_str());
        let features = crate::gates::feature_attr(&m.meta.attrs.feature);
        let cfg = &quote! { #cfg #features };
        if let Some(bound) = crate::calls::form(m) {
            return bound.map(|()| Vec::new());
        }
        let unbound = |e: &&JsEntry| !crate::calls::bound(e);
        if let Some(e) = m.meta.attrs.js.iter().find(unbound) {
            return Err(format!("`@js({})`", js_entry(e)));
        }
        let failure = self.fails_after_result(m, cx, at)?;
        // JS has no assignment to another module's binding.
        let binding = at.module.is_some() && self.js_namespace(at).is_empty();
        if let (MemberKind::Set(_), Owner::Free, true) = (&m.kind, owner, binding) {
            return Err("the setter of a module's export, which only the module assigns".into());
        }
        let cx = &crate::generics::inside(cx, m);
        // What never returns is only ever caught, as is a future that
        // never resolves.
        let diverges = m.result == Type::Never;
        let unresolved = matches!(&m.result, Type::Future(t, _) if **t == Type::Never);
        let throws = failure.is_some() || diverges || unresolved;
        let mut scope: Vec<&TypeParam> = match owner {
            Owner::Type { tparams, .. } => tparams.iter().collect(),
            Owner::Free => Vec::new(),
        };
        // A member's own parameter shadows its type's of the same name.
        let own: Vec<&TypeParam> = crate::generics::named(m).collect();
        scope.retain(|p| own.iter().all(|own| own.name != p.name));
        scope.extend(own);
        let mut params = Vec::new();
        let plan = self.computed(m, cx)?;
        let method = !m.is_static && !matches!(m.kind, MemberKind::New(_));
        let mut fresh = self.fresh(&scope, v, method);
        let named = v.args.iter().map(|a| a.name.as_str());
        let named = self.names.params(&self.rust_mod_at(at), named);
        for (a, id) in v.args.iter().zip(named) {
            let slot = match &a.arm.given {
                Given::Param(ty) => {
                    // A setter's value is its one parameter, under any name.
                    let set = matches!(m.kind, MemberKind::Set(_));
                    let unshared = |p: &Param| p.unshared && (set || p.name == a.name);
                    let unshared = m.params.iter().any(unshared);
                    // JS spreads a rest, copying it out of any view.
                    let mode = match a.rest {
                        true => None,
                        false => self.slice_mode(&a.arm.ty, unshared && shared, cx),
                    };
                    let hoisted = match (&m.kind, a.rest) {
                        (MemberKind::Method(_) | MemberKind::New(_), false) => {
                            self.hoisted(&a.arm.ty, cx, at, &mut fresh)?
                        }
                        (MemberKind::Set(_), false) => {
                            self.typed_array_of(&a.arm.ty, cx, &mut fresh.params)
                        }
                        _ => None,
                    };
                    Slot::param(&a.name, hoisted.unwrap_or_else(|| ty.clone()), mode)
                }
                // The import takes a string constant as it takes any string.
                Given::Const(value @ ts_gen_abi::ir::Literal::Str(_)) => Slot {
                    ty: self.ty(&Type::Str, cx, at, Pos::Arg)?,
                    ..Slot::constant(&a.name, value)
                },
                Given::Const(value) => Slot::constant(&a.name, value),
                Given::Undefined => Slot::undefined(&a.name),
                Given::Filled(ty, fill) => Slot::filled(&a.name, ty.clone(), fill.clone()),
                // What the wrapper passes is stated once its steps are.
                Given::Computed(_) => Slot::computed(&a.name, quote! {}),
            };
            let computed = matches!(a.arm.given, Given::Computed(_));
            let routed = plan.as_ref().is_some_and(|p| p.routed.contains(&a.name));
            params.push(Slot {
                name: id,
                routed: routed && !computed,
                ..slot
            });
        }
        // A `buffer` the callable returns is read as its bytes, but for
        // one held by the promise a binding hands back.
        let held = self.options.promise_returns == PromiseReturns::Promise;
        let bytes = match (&m.kind, &m.result) {
            (MemberKind::Method(_), Type::Future(..)) if held => None,
            (MemberKind::Method(_), Type::Future(awaited, _)) => self.bytes(awaited, cx)?,
            (MemberKind::Method(_) | MemberKind::Get(_), result) => self.bytes(result, cx)?,
            _ => None,
        };
        let wrapped = wrappers::Function::wrapped(&params) || bytes.is_some() || plan.is_some();
        let variadic = v.args.iter().any(|a| a.rest).then(|| quote! { variadic });
        let of_type: &[TypeParam] = match owner {
            Owner::Type { tparams, .. } => tparams,
            Owner::Free => &[],
        };
        // The `impl` over the type's parameters declares one a member
        // names its own after.
        let fresh_name = |p: &&TypeParam| of_type.iter().all(|t| t.name != p.name);
        let own: Vec<&TypeParam> = m.tparams.iter().filter(fresh_name).collect();
        let fails = failure.is_some();
        let error = failure.map_or_else(|| self.error_type(), |f| f.error);
        let ns = js_namespace_attr(&self.js_namespace(at));
        let doc = self.documented(&m.meta);
        let declared = crate::calls::js_name(m);
        let js = naming.js.unwrap_or(&declared);
        let sig = Signature {
            args: &v.args,
            result: &m.result,
            called: matches!(m.kind, MemberKind::Method(_)),
            own: &m.tparams,
            fresh: &fresh.params,
            family: match owner {
                Owner::Type { loc, .. } => self.family(loc),
                Owner::Free => None,
            },
            cx,
            at,
        };
        // An import a wrapper's steps call declares what it names of the
        // binding's parameters.
        let declares = |slots: &[Slot], args: &[Arg]| {
            let f = Function {
                attrs: Vec::new(),
                name: String::new(),
                js: None,
                params: slots,
                value: None,
                ret: None,
                asyncness: false,
                fail: Fail::Never,
            };
            let (result, called) = (&Type::Unit, false);
            let sig = Signature {
                args,
                result,
                called,
                ..sig
            };
            self.generics(&scope, &f, &sig)
        };
        // The steps are the same in every form but for how they fail, so
        // one that can't be stated is found before any is emitted.
        if let Some(plan) = &plan {
            let (_, passed) = self.steps(
                plan,
                &v.args,
                &params,
                Fail::Result,
                true,
                &error,
                &declares,
            )?;
            for (place, value) in passed {
                let computed = |a: &Arg| matches!(a.arm.given, Given::Computed(at) if at == place);
                let at = v.args.iter().position(computed);
                let slot = &mut params[at.expect("a computed argument has its position")];
                slot.constant = Some(wrappers::Constant {
                    value,
                    literal: true,
                });
            }
        }
        let emit_one = |f: Function<'_>, read: Option<wrappers::Read>| {
            // The wrapper declares what all it takes names, and the import
            // what it is passed does.
            let (wide, wrapper_bounds) = self.generics(&scope, &f, &sig);
            let (generics, bounds) = match f.params.iter().any(|s| s.routed) {
                false => (wide.clone(), wrapper_bounds.clone()),
                true => {
                    let given = f.params.iter().filter(|s| !s.receiver).zip(&v.args);
                    let kept = given.filter(|(s, _)| !s.routed);
                    let args: Vec<Arg> = kept.map(|(_, a)| a.clone()).collect();
                    let params: Vec<Slot> =
                        f.params.iter().filter(|s| !s.routed).cloned().collect();
                    let import = Function {
                        attrs: Vec::new(),
                        name: String::new(),
                        js: None,
                        params: &params,
                        value: f.value.clone(),
                        ret: f.ret.clone(),
                        asyncness: f.asyncness,
                        fail: f.fail,
                    };
                    let args = &args[..];
                    self.generics(&scope, &import, &Signature { args, ..sig })
                }
            };
            let computed = plan.as_ref().map(|plan| {
                let slots: Vec<Slot> = f.params.iter().filter(|s| !s.receiver).cloned().collect();
                let steps = self.steps(
                    plan,
                    &v.args,
                    &slots,
                    f.fail,
                    f.asyncness,
                    &error,
                    &declares,
                );
                steps
                    .expect("steps stated in one form are stated in each")
                    .0
            });
            // A wrapper in the `impl` over its type's parameters declares
            // its member's own.
            let method = f.params.first().is_some_and(|s| s.receiver);
            let hoisted = |p: &TypeParam| sig.fresh.iter().any(|h| h.name == p.name);
            // wasm-bindgen declares a static on its type's defaults, but
            // one returning the type itself on that result, with the
            // parameters it names.
            let returned = match owner {
                Owner::Type { ident, path, .. } if !method => {
                    // The bare type is its defaults.
                    let bare = |v: &TokenStream| v.to_string() == ident.to_string();
                    let of = |v: &&TokenStream| heads(v, ident) && !bare(v) && !names(v, "as");
                    let own = |v: &TokenStream| v.to_string() == path.to_string();
                    f.value.as_ref().filter(of).map(|v| (v, own(v)))
                }
                _ => None,
            };
            let generic = !of_type.is_empty() && (method || matches!(returned, Some((_, true))));
            let (on, wrapper_generics) = match returned {
                _ if generic => (None, self.generics(&own, &f, &sig).0),
                Some((v, false)) => {
                    let (held, rest): (Vec<_>, Vec<_>) =
                        scope.iter().partition(|p| names(v, &p.name) && !hoisted(p));
                    let held = self.generics(&held, &f, &sig).0;
                    (Some(quote! { #held #v }), self.generics(&rest, &f, &sig).0)
                }
                _ => (None, wide),
            };
            let mut attrs = f.attrs;
            attrs.extend(f.js.map(|js| quote! { js_name = #js }));
            let described = wrappers::Function {
                doc: &doc,
                cfg,
                attrs,
                name: &f.name,
                generics,
                wrapper_generics,
                bounds,
                wrapper_bounds,
                slots: f.params,
                ret: f.ret,
                asyncness: f.asyncness,
                private: matches!(owner, Owner::Type { private: true, .. }),
                call: match (owner, method) {
                    (Owner::Free, _) => Call::Free,
                    (_, true) => Call::Method,
                    (_, false) => Call::Static,
                },
                read,
                computed,
            };
            let twin = self.keyed_twin(v, owner, &described, generic, cx, at);
            let binding = wrappers::binding(described, generic);
            let wrapper = binding.wrapper.or(twin);
            Binding {
                wrapper: wrapper.map(|w| wrappers::Wrapper { on, ..w }),
                ..binding
            }
        };
        // A result read as bytes keeps its handle in a twin, which stands
        // before the import the bytes are read from.
        let emit = |f: Function<'_>| {
            let Some((_, bytes)) = bytes.as_ref().filter(|_| f.value.is_some()) else {
                return emit_one(f, None);
            };
            let text = |t: &Option<TokenStream>| t.as_ref().map(ToString::to_string);
            let catch = text(&f.ret) != text(&f.value);
            let caught = |v: &TokenStream| match catch {
                true => quote! { Result<#v, #error> },
                false => v.clone(),
            };
            let twin = Function {
                attrs: f.attrs.clone(),
                name: naming.name(&format!("{}_js_buffer", f.name)),
                ret: Some(caught(&bytes.handle)),
                value: Some(bytes.handle.clone()),
                ..f
            };
            let read = wrappers::Read {
                ret: f.ret.clone().expect("a value read is returned"),
                value: bytes.read.clone(),
                caught: catch,
            };
            let import = Function {
                ret: Some(caught(&bytes.import)),
                ..f
            };
            wrappers::beside(emit_one(twin, None), emit_one(import, Some(read)))
        };
        let caught = |value: &Option<TokenStream>| match value {
            Some(v) => quote! { Result<#v, #error> },
            None => quote! { Result<(), #error> },
        };
        // Element access has a key in place of a JS name, and the JS call
        // of no argument list: `o[k]`, `o[k] = v`, `delete o[k]`.
        let indexing = match m.indexing() {
            Some(_) if matches!(owner, Owner::Free) => {
                return Err("element access outside a type".into())
            }
            Some(_) if variadic.is_some() => {
                return Err("element access by a rest parameter".into())
            }
            Some(Indexing::Get) if params.len() == 1 => Some(quote! { indexing_getter }),
            Some(Indexing::Set) if params.len() == 2 => Some(quote! { indexing_setter }),
            Some(Indexing::Delete) if params.len() == 1 => Some(quote! { indexing_deleter }),
            Some(_) => return Err("element access of no one key".into()),
            None => None,
        };
        // The JS name a binding named `name` states, if it must.
        let stated = |name: &str| {
            let named = wrapped || needs_js_name(&fn_ident(name), js);
            (named && indexing.is_none()).then_some(js)
        };
        let (instance, statics) = match owner {
            Owner::Type {
                ident,
                path,
                js_class,
                ..
            } => {
                let mut statics = vec![quote! { static_method_of = #ident }];
                statics.extend(js_class.map(|c| quote! { js_class = #c }));
                statics.extend(ns.clone());
                (Some(Slot::this(path)), statics)
            }
            Owner::Free => (None, Vec::new()),
        };
        match (&m.kind, owner) {
            // A constructor a variable runs states the variable where the
            // binding isn't `new`.
            (MemberKind::New(_), Owner::Type { path, js_class, .. }) => {
                let mut attrs = vec![quote! { constructor }];
                attrs.extend(variadic);
                attrs.extend(js_class.map(|c| quote! { js_class = #c }));
                attrs.extend(ns);
                attrs.extend(throws.then(|| quote! { catch }));
                // A reading states the instance it makes.
                let made = match &m.result {
                    Type::Unit => quote! { #path },
                    made => self.ty(made, cx, at, Pos::Ret)?,
                };
                let value = Some(made.clone());
                let ret = match throws {
                    true => caught(&value),
                    false => made,
                };
                Ok(vec![emit(Function {
                    attrs,
                    name: name.to_string(),
                    js: naming.js.filter(|_| name != "new"),
                    params: &params,
                    value,
                    ret: Some(ret),
                    asyncness: false,
                    fail: Fail::caught(throws),
                })])
            }
            (MemberKind::New(_), _) => Err("a named constructor".into()),
            (MemberKind::Method(_), _) => {
                let (head, tail) = match (owner, m.is_static) {
                    (Owner::Type { .. }, true) => (statics, Vec::new()),
                    (Owner::Type { .. }, false) => {
                        params.insert(0, instance.expect("a type's member has `this`"));
                        (vec![quote! { method }], Vec::new())
                    }
                    (Owner::Free, _) => (Vec::new(), ns.into_iter().collect()),
                };
                let attrs = |catch: bool| {
                    let mut attrs = head.clone();
                    attrs.extend(indexing.clone());
                    attrs.extend(variadic.clone());
                    attrs.extend(catch.then(|| quote! { catch }));
                    attrs
                };
                let finish = |mut f: Function<'_>| {
                    // A name only the wrapper's import states follows the
                    // namespace.
                    let late = !needs_js_name(&fn_ident(&f.name), js);
                    let stated = f.js.take().map(|js| quote! { js_name = #js });
                    f.attrs.extend(stated.clone().filter(|_| !late));
                    f.attrs.extend(tail.clone());
                    f.attrs.extend(stated.filter(|_| late));
                    emit(f)
                };
                let mut out = Vec::new();
                if let Type::Future(awaited, _) = &m.result {
                    // A promise that never resolves awaits nothing.
                    let never = **awaited == Type::Never;
                    let awaited = match never {
                        true => &Type::Unit,
                        false => &**awaited,
                    };
                    let mode = self.options.promise_returns;
                    let rejects = throws && error.to_string() != "JsValue";
                    let values = match self.awaited_list(awaited, cx, at)? {
                        Some(list) => vec![("", Some(list))],
                        None => self.values(awaited, &bytes, cx, at)?,
                    };
                    let names = naming.names(name, values.iter().map(|v| v.0));
                    for (name, (_, value)) in names.iter().cloned().zip(values) {
                        // The promise alone is a sync binding, its throw a
                        // rejection: it awaits as the `async fn` does.
                        let promise = (mode == PromiseReturns::Promise).then(|| {
                            let unit = match never || self.options.experimental_generic_mono {
                                true => quote! { () },
                                false => quote! { Undefined },
                            };
                            let value = value.clone().unwrap_or(unit);
                            match rejects {
                                true => quote! { Promise<#value, #error> },
                                false => quote! { Promise<#value> },
                            }
                        });
                        out.push(finish(Function {
                            attrs: attrs(throws),
                            js: stated(&name),
                            name,
                            params: &params,
                            ret: match (&promise, throws) {
                                (Some(promise), _) => Some(promise.clone()),
                                (None, true) => Some(caught(&value)),
                                (None, false) => value.clone(),
                            },
                            value,
                            asyncness: promise.is_none(),
                            fail: match promise.is_some() {
                                true => Fail::rejected(throws),
                                false => Fail::caught(throws),
                            },
                        }));
                    }
                    if mode != PromiseReturns::Both {
                        return Ok(out);
                    }
                    let settled = Type::Future(Box::new(awaited.clone()), Path::err());
                    let promise = self.ty(&settled, cx, at, Pos::Ret)?;
                    // The promise handed back unresolved rejects only with
                    // what the IR says it does.
                    let promise = match rejects && fails {
                        true => rejecting_with(promise, &error),
                        false => promise,
                    };
                    // A catching import keeps the promise, which a throw
                    // rejects, but for a throw the IR states apart.
                    let name = naming.name(&format!("{}_promise", names[0]));
                    out.push(finish(Function {
                        attrs: attrs(throws),
                        js: stated(&name),
                        name,
                        params: &params,
                        value: None,
                        ret: Some(match m.throws.is_some() {
                            true => quote! { Result<#promise, #error> },
                            false => promise,
                        }),
                        asyncness: false,
                        fail: match m.throws.is_some() {
                            true => Fail::Result,
                            false => Fail::rejected(throws),
                        },
                    }));
                    return Ok(out);
                }
                let values = self.values(&m.result, &bytes, cx, at)?;
                let names = naming.names(name, values.iter().map(|v| v.0));
                let primary = names[0].clone();
                let mut bound: Vec<_> =
                    names.into_iter().zip(values.iter().map(|v| &v.1)).collect();
                // `toString()` is `Display`, which `ToString` reads: only
                // the catching binding stands, `Display` calling it.
                let display = !m.is_static && v.args.is_empty() && m.result == Type::Str;
                let display = display && indexing.is_none();
                if let (true, "toString", Owner::Type { path, .. }) = (display, js, owner) {
                    let read = &values[0].1;
                    bound.retain(|(_, value)| !std::ptr::eq(*value, read));
                    let caller = match throws {
                        true => naming.name(&format!("try_{primary}")),
                        false => "__to_string".to_string(),
                    };
                    let caught = Function {
                        attrs: attrs(true),
                        js: Some(js),
                        name: caller.clone(),
                        params: &params,
                        ret: Some(caught(read)),
                        value: read.clone(),
                        asyncness: false,
                        fail: Fail::Result,
                    };
                    match throws {
                        true => out.push(finish(caught)),
                        false => {
                            let (generics, bounds) = self.generics(&scope, &caught, &sig);
                            out.push(Binding::import(quote! {
                                #[wasm_bindgen(method, catch, js_name = #js)]
                                fn __to_string #generics (this: &#path) -> Result<String, #error> #bounds;
                            }));
                        }
                    }
                    naming.display(&doc, &caller);
                }
                for (name, value) in bound {
                    out.push(finish(Function {
                        attrs: attrs(throws),
                        js: stated(&name),
                        name,
                        params: &params,
                        ret: match throws {
                            true => Some(caught(value)),
                            false => value.clone(),
                        },
                        value: value.clone(),
                        asyncness: false,
                        fail: Fail::caught(throws),
                    }));
                }
                Ok(out)
            }
            (MemberKind::Get(_), _) => {
                let mut attrs = match (owner, m.is_static) {
                    (Owner::Free, _) => ns.into_iter().collect(),
                    (_, true) => statics,
                    (_, false) => {
                        params.insert(0, instance.expect("a type's member has `this`"));
                        vec![quote! { method }]
                    }
                };
                attrs.push(quote! { getter });
                let mut out = Vec::new();
                // A property that is never read is still a value to JS.
                let read = match &m.result {
                    Type::Never => &Type::Any,
                    read => read,
                };
                let values = self.values(read, &bytes, cx, at)?;
                let names = naming.names(name, values.iter().map(|v| v.0));
                for (name, (_, value)) in names.into_iter().zip(values) {
                    // A name only a twin's import states follows the catch.
                    let mut attrs = attrs.clone();
                    let late = !needs_js_name(&fn_ident(&name), js);
                    let stated = stated(&name).map(|js| quote! { js_name = #js });
                    attrs.extend(stated.clone().filter(|_| !late));
                    attrs.extend(fails.then(|| quote! { catch }));
                    attrs.extend(stated.filter(|_| late));
                    out.push(emit(Function {
                        attrs,
                        js: None,
                        name,
                        params: &params,
                        ret: match fails {
                            true => Some(caught(&value)),
                            false => value.clone(),
                        },
                        value,
                        asyncness: false,
                        fail: Fail::caught(fails),
                    }));
                }
                Ok(out)
            }
            (MemberKind::Set(_), _) => {
                if params.len() != 1 {
                    return Err("a setter of no one value".into());
                }
                let mut attrs = match (owner, m.is_static) {
                    (Owner::Free, _) => ns.into_iter().collect(),
                    (_, true) => statics,
                    (_, false) => {
                        params.insert(0, instance.expect("a type's member has `this`"));
                        vec![quote! { method }]
                    }
                };
                attrs.push(quote! { setter });
                attrs.extend(fails.then(|| quote! { catch }));
                // wasm-bindgen reads a setter's JS name off its own.
                let name = &naming.name(name);
                let inferred = fn_ident(name).to_string();
                let inferred = inferred.strip_prefix("set_").unwrap_or(&inferred);
                Ok(vec![emit(Function {
                    attrs,
                    js: (wrapped || inferred != js).then_some(js),
                    name: name.to_string(),
                    params: &params,
                    value: None,
                    ret: fails.then(|| caught(&None)),
                    asyncness: false,
                    fail: Fail::caught(fails),
                })])
            }
            // A constant is no callable: its container declares it.
            (MemberKind::Const(..), _) => Ok(Vec::new()),
        }
    }

    /// The forms a result is read in, as a name suffix and the value:
    /// as Rust's strings, and under mono as JS strings too, where that
    /// is another type.
    fn values(
        &self,
        result: &Type,
        bytes: &Option<(TokenStream, Bytes)>,
        cx: &Context<'_>,
        at: &At<'_>,
    ) -> Result<Vec<(&'static str, Option<TokenStream>)>, Unbound> {
        // What never returns is caught with nothing to read.
        if matches!(result, Type::Unit | Type::Never) {
            return Ok(vec![("", None)]);
        }
        if let Some((read, _)) = bytes {
            return Ok(vec![("", Some(read.clone()))]);
        }
        let read = self.ty(result, cx, at, Pos::Ret)?;
        let mut out = vec![("", Some(read.clone()))];
        if self.options.experimental_generic_mono {
            let handles = self.ty(result, cx, at, Pos::RetJs)?;
            if handles.to_string() != read.to_string() {
                out.push(("_js_string", Some(handles)));
            }
        }
        Ok(out)
    }

    /// The error a `catch` binding returns where the IR names none.
    pub(crate) fn error_type(&self) -> TokenStream {
        match &self.options.error_type {
            Some(path) => {
                let path: syn::Path = syn::parse_str(path).expect("`--error-type` is a Rust path");
                quote! { #path }
            }
            None => quote! { JsValue },
        }
    }
}

/// `Promise<T>` as `Promise<T, E>`: the promise rejects with `rejects`.
fn rejecting_with(promise: TokenStream, rejects: &TokenStream) -> TokenStream {
    let Ok(mut ty) = syn::parse2::<syn::TypePath>(promise.clone()) else {
        return promise;
    };
    match ty.path.segments.last_mut().map(|s| &mut s.arguments) {
        Some(syn::PathArguments::AngleBracketed(args)) if args.args.len() == 1 => {
            args.args.push(syn::parse_quote! { #rejects });
            quote! { #ty }
        }
        _ => promise,
    }
}

/// Whether `tokens` are the type `ident`, over any arguments.
fn heads(tokens: &TokenStream, ident: &syn::Ident) -> bool {
    let mut tokens = tokens.clone().into_iter();
    let head = matches!(tokens.next(), Some(TokenTree::Ident(id)) if id == *ident);
    head && tokens
        .next()
        .is_none_or(|t| matches!(t, TokenTree::Punct(p) if p.as_char() == '<'))
}

/// Whether `tokens` name the type parameter the IR names `name`: bare,
/// and not as a later segment of a path.
pub(crate) fn names(tokens: &TokenStream, name: &str) -> bool {
    fn named(tokens: &TokenStream, name: &syn::Ident) -> bool {
        let mut colons = 0;
        tokens.clone().into_iter().any(|t| {
            let before = std::mem::take(&mut colons);
            match t {
                TokenTree::Ident(id) => before < 2 && id == *name,
                TokenTree::Group(g) => named(&g.stream(), name),
                TokenTree::Punct(p) if p.as_char() == ':' => {
                    colons = before + 1;
                    false
                }
                _ => false,
            }
        })
    }
    named(tokens, &cased(Kind::Type, name))
}

fn js_entry(e: &JsEntry) -> &'static str {
    match e {
        JsEntry::Literal(_) => "literal",
        JsEntry::Instance(_) => "instance",
        JsEntry::Name(_) => "name",
        JsEntry::Object(_) => "object",
        JsEntry::Index => "index",
        JsEntry::Delete => "delete",
        JsEntry::Symbol(_) => "symbol",
        JsEntry::This(_) => "this",
        JsEntry::Args(_) => "args",
        JsEntry::Super(_) => "super",
        JsEntry::Let(..) => "let",
        JsEntry::Cancel(_) => "cancel",
        JsEntry::New(_) => "new",
        JsEntry::Getter => "getter",
        JsEntry::Setter => "setter",
        JsEntry::Optional => "optional",
    }
}

impl Gen<'_> {
    /// The doc of `meta`, and its deprecation, as the attributes of an
    /// item the macro passes them on to.
    pub(crate) fn documented(&self, meta: &ts_gen_abi::ir::Meta) -> TokenStream {
        let doc = doc(&meta.doc);
        let deprecated = self.deprecated(meta);
        quote! { #doc #deprecated }
    }

    /// `#[deprecated]` for a deprecated `meta`, with its note.
    pub(crate) fn deprecated(&self, meta: &ts_gen_abi::ir::Meta) -> Option<TokenStream> {
        let deprecated = meta.attrs.deprecated.as_ref()?;
        self.deprecates.set(true);
        Some(match &deprecated.note {
            Some(note) => quote! { #[deprecated(note = #note)] },
            None => quote! { #[deprecated] },
        })
    }
}

/// The deprecation of `meta` as a line of doc: what a type and a variant
/// the macro expands say. Its expansion names them where no `allow` of
/// the output reaches, so the attribute would warn of the bindings
/// themselves.
pub(crate) fn deprecated_doc(meta: &ts_gen_abi::ir::Meta) -> TokenStream {
    let line = match meta.attrs.deprecated.as_ref().map(|d| &d.note) {
        Some(Some(note)) => format!(" **Deprecated:** {note}"),
        Some(None) => " **Deprecated.**".to_string(),
        None => return quote! {},
    };
    let lines = line.lines();
    quote! { #(#[doc = #lines])* }
}

/// `meta`'s doc, then its deprecation note where `noted`, a blank line
/// apart so the note is a paragraph of its own.
pub(crate) fn doc_then_deprecated(meta: &ts_gen_abi::ir::Meta, noted: bool) -> TokenStream {
    let text = doc(&meta.doc);
    if !noted || meta.attrs.deprecated.is_none() {
        return text;
    }
    let gap = meta.doc.is_some().then(|| quote! { #[doc = ""] });
    let note = deprecated_doc(meta);
    quote! { #text #gap #note }
}

/// A doc string as `#[doc]` attributes, one per line.
pub(crate) fn doc(doc: &Option<String>) -> TokenStream {
    let Some(text) = doc else {
        return quote! {};
    };
    let lines = text.lines().map(|line| {
        let line = match line.is_empty() {
            true => String::new(),
            false => format!(" {line}"),
        };
        quote! { #[doc = #line] }
    });
    quote! { #(#lines)* }
}

#[cfg(test)]
mod tests {
    use crate::{rust, GenerateOptions, PromiseReturns};

    #[track_caller]
    fn has(out: &str, item: &str) {
        let flat = |s: &str| s.split_whitespace().collect::<Vec<_>>().join(" ");
        assert!(flat(out).contains(&flat(item)), "no `{item}` in:\n{out}");
    }

    #[test]
    fn a_static_s_wrapper_stands_where_wasm_bindgen_declares_its_import() {
        let ir = "ir 1;\nenum E { A(str); @js(\"k\") K; }\nclass C<T, U> { static a(p: E): U; static b(p: E): C<T, U>; static c(p: E): C<Str, U>; static f(p: T, q: E): f64; static h<M>(p: E, m: M): C<M, U>; }";
        let out = rust(ir, &GenerateOptions::new());
        let g = "::wasm_bindgen::JsGeneric";
        // The type's defaults have a static, but one returning the type.
        has(&out, &format!("impl C {{ pub fn a_k<U: {g}>() -> U {{ Self::__a_k(\"k\") }} pub fn f_k<T: {g}>(p: &T) -> f64 {{ Self::__f_k(p, \"k\") }} }}"));
        has(&out, &format!("impl<T: {g}, U: {g}> C<T, U> {{ pub fn b_k() -> C<T, U> {{ Self::__b_k(\"k\") }} }}"));
        has(&out, &format!("impl<U: {g}> C<JsString, U> {{ pub fn c_k() -> C<JsString, U> {{ Self::__c_k(\"k\") }} }}"));
        has(&out, &format!("impl<U: {g}, M: {g}> C<M, U> {{ pub fn h_k(m: &M) -> C<M, U> {{ Self::__h_k(\"k\", m) }} }}"));
    }

    #[test]
    fn element_access_is_an_indexing_import() {
        let ir = "ir 1;\nclass A {}\nclass C {\n  @js(index) at(i: u32): A?;\n  @js(index) at(key: str): A?;\n  @js(index) setAt(i: u32, value: A) throws;\n  @js(delete) removeAt(key: str) throws;\n  @js(index) static at(key: str): f64?;\n  @js(delete) static removeAt(key: str);\n}\n@js(index) free(i: u32): A?;";
        let out = rust(ir, &GenerateOptions::new());
        has(
            &out,
            "#[wasm_bindgen(method, indexing_getter)] pub fn at(this: &C, i: u32) -> Option<A>;",
        );
        has(&out, "#[wasm_bindgen(method, indexing_getter)] pub fn at_with_key(this: &C, key: &str) -> Option<A>;");
        has(&out, "#[wasm_bindgen(method, indexing_setter, catch)] pub fn set_at(this: &C, i: u32, value: &A) -> Result<(), JsValue>;");
        has(&out, "#[wasm_bindgen(method, indexing_deleter, catch)] pub fn remove_at(this: &C, key: &str) -> Result<(), JsValue>;");
        has(&out, "# [wasm_bindgen (static_method_of = C , indexing_getter)] pub fn at_static(key: &str) -> Option<f64>;");
        has(&out, "# [wasm_bindgen (static_method_of = C , indexing_deleter)] pub fn remove_at_static(key: &str);");
        assert!(!out.contains("js_name"), "{out}");
        let said = crate::warnings(ir, &GenerateOptions::new());
        assert_eq!(
            said,
            "`free`: no binding for element access outside a type; skipped"
        );
    }

    #[test]
    fn element_access_named_as_a_member_is_takes_index() {
        let ir = "ir 1;\nclass C {\n  @js(index) at(i: u32): str?;\n  @js(index) setAt(i: u32, value: str);\n  @js(index) toString(i: u32): str?;\n  at(index: i32): str?;\n  get setAt(): f64;\n}";
        let out = rust(ir, &GenerateOptions::new());
        has(
            &out,
            "#[wasm_bindgen(method)] pub fn at(this: &C, index: i32) -> Option<String>;",
        );
        has(&out, "#[wasm_bindgen(method, indexing_getter)] pub fn at_index(this: &C, i: u32) -> Option<String>;");
        has(
            &out,
            "#[wasm_bindgen(method, getter, js_name = \"setAt\")] pub fn set_at(this: &C) -> f64;",
        );
        has(&out, "#[wasm_bindgen(method, indexing_setter)] pub fn set_at_index(this: &C, i: u32, value: &str);");
        has(&out, "#[wasm_bindgen(method, indexing_getter)] pub fn to_string(this: &C, i: u32) -> Option<String>;");
    }

    #[test]
    fn element_access_leaves_a_property_its_setter_s_name() {
        let ir = "ir 1;\nclass C {\n  get at(): str;\n  set at(value: str);\n  @js(index) at(key: str): str?;\n  @js(index) setAt(key: str, value: str);\n}";
        let out = rust(ir, &GenerateOptions::new());
        has(
            &out,
            "#[wasm_bindgen(method, setter)] pub fn set_at(this: &C, val: &str);",
        );
        has(&out, "#[wasm_bindgen(method, indexing_getter)] pub fn at_index(this: &C, key: &str) -> Option<String>;");
        has(&out, "#[wasm_bindgen(method, indexing_setter)] pub fn set_at_index(this: &C, key: &str, value: &str);");
    }

    #[test]
    fn element_access_leaves_a_factory_its_private_setter_s_name() {
        let ir = "ir 1;\ninterface D {\n  @js(object = { at = at }) new(at: str);\n  get at(): str;\n  @js(index) at(key: str): str?;\n  @js(index) setAt(key: str, value: str);\n}";
        let out = rust(ir, &GenerateOptions::new());
        has(&out, "#[wasm_bindgen(method, indexing_setter)] pub fn set_at_index(this: &D, key: &str, value: &str);");
        has(
            &out,
            "#[wasm_bindgen(method, setter)] fn set_at(this: &D, val: &str);",
        );
        assert_eq!(out.matches("fn set_at(").count(), 1, "{out}");
    }

    #[test]
    fn a_read_only_field_s_private_setter_is_named_apart_from_a_getter() {
        let ir = "ir 1;\ninterface E {\n  @js(object = { at = at, setAt = setAt }) new(at: str, setAt: str);\n  get at(): str;\n  get setAt(): str;\n}";
        let out = rust(ir, &GenerateOptions::new());
        has(&out, "#[wasm_bindgen(method, getter, js_name = \"setAt\")] pub fn set_at(this: &E) -> String;");
        assert_eq!(out.matches("fn set_at(").count(), 1, "{out}");
        has(&out, "inner.set_at_2(at);");
    }

    #[test]
    fn element_access_is_inherited_apart_from_a_method_of_its_name() {
        let ir = "ir 1;\nclass Item {}\ninterface P1 { get size(): f64; }\ninterface P2 { @js(index) at(key: str): Item?; @js(index) setAt(key: str, value: Item); }\ninterface P3 { at(index: f64): Item?; }\ninterface K2 extends P1, P2 { at(index: f64): Item?; }\ninterface K3 extends P1, P3 { @js(index) at(key: str): Any?; }\ninterface K4 extends P1, P2, P3 {}\ninterface K5 extends P1, P3, P2 {}";
        let out = rust(ir, &GenerateOptions::new());
        for k in ["K2", "K4", "K5"] {
            has(
                &out,
                &format!(
                    "#[wasm_bindgen(method)] pub fn at(this: &{k}, index: f64) -> Option<Item>;"
                ),
            );
            has(&out, &format!("#[wasm_bindgen(method, indexing_getter)] pub fn at_index(this: &{k}, key: &str) -> Option<Item>;"));
            has(&out, &format!("#[wasm_bindgen(method, indexing_setter)] pub fn set_at(this: &{k}, key: &str, value: &Item);"));
        }
        has(
            &out,
            "#[wasm_bindgen(method)] pub fn at(this: &K3, index: f64) -> Option<Item>;",
        );
        has(&out, "#[wasm_bindgen(method, indexing_getter)] pub fn at_index(this: &K3, key: &str) -> JsValue;");
    }

    #[test]
    fn element_access_named_as_a_member_its_type_derefs_to_takes_index() {
        let ir = "ir 1;\nclass Item {}\ninterface P { at(index: f64): Item?; get name(): str; set name(value: str); @js(index) item(key: str): Item?; }\ninterface C extends P { @js(index) at(i: u32): Item?; @js(index) name(key: str): str?; @js(index) setName(key: str, value: str); @js(index) item(i: u32): Item?; }";
        let out = rust(ir, &GenerateOptions::new());
        has(&out, "#[wasm_bindgen(method, indexing_getter)] pub fn at_index(this: &C, i: u32) -> Option<Item>;");
        has(&out, "#[wasm_bindgen(method, indexing_getter)] pub fn name_index(this: &C, key: &str) -> Option<String>;");
        has(&out, "#[wasm_bindgen(method, indexing_setter)] pub fn set_name_index(this: &C, key: &str, value: &str);");
        // An access the parent has by another key is declared here with it.
        has(&out, "#[wasm_bindgen(method, indexing_getter)] pub fn item(this: &C, key: &str) -> Option<Item>;");
        has(&out, "#[wasm_bindgen(method, indexing_getter)] pub fn item_with_i(this: &C, i: u32) -> Option<Item>;");
    }

    #[test]
    fn an_inherited_field_s_setter_is_named_apart_from_a_member() {
        let ir = "ir 1;\ninterface B1 {\n  @js(object = { a = a }) new(a: str);\n  get a(): str;\n}\ninterface B2 extends B1 {\n  @js(object = { a = a, setA = setA }) new(a: str, setA: str);\n  get setA(): str;\n}\ninterface B3 extends B1 {\n  @js(object = { a = a }) new(a: str);\n  setA(v: str);\n}\ninterface B4 {\n  @js(object = { a = a }) new(a: str);\n  get a(): str;\n  set a(value: str);\n}\ninterface B5 extends B4 {\n  @js(object = { a = a, setA = setA }) new(a: str, setA: str);\n  get setA(): str;\n}\ninterface B6 extends B5 {\n  @js(object = { a = a, setA = setA }) new(a: str, setA: str);\n}";
        let out = rust(ir, &GenerateOptions::new());
        // A read-only field's private setter is named in the child's scope.
        for b in ["B2", "B3"] {
            assert_eq!(
                out.matches(&format!("fn set_a(this: &{b}")).count(),
                1,
                "{out}"
            );
            has(&out, &format!("fn set_a_2(this: &{b}, val: &str);"));
        }
        // A parent's setter the child's getter is found in place of is
        // declared in the child, and in a child of that.
        for b in ["B5", "B6"] {
            has(&out, &format!("#[wasm_bindgen(method, getter, js_name = \"setA\")] pub fn set_a(this: &{b}) -> String;"));
            has(&out, &format!("#[wasm_bindgen(method, setter, js_name = \"a\")] pub fn set_a_2(this: &{b}, val: &str);"));
        }
        assert_eq!(out.matches("inner.set_a_2(a);").count(), 4, "{out}");
        assert_eq!(out.matches("inner.set_a(a);").count(), 2, "{out}");
    }

    #[test]
    fn element_access_is_inherited_by_each_key() {
        let ir = "ir 1;\nclass Item {}\ninterface P1 { get size(): f64; }\ninterface PS { @js(index) at(key: str): Item?; @js(index) setAt(key: str, value: Item); }\ninterface PN { @js(index) at(i: u32): Item?; @js(index) setAt(i: u32, value: Item); }\ninterface K6 extends P1, PS { @js(index) at(i: u32): Item?; @js(index) setAt(i: u32, value: Item); }\ninterface K7 extends PS { @js(index) at(i: u32): Item?; @js(index) setAt(i: u32, value: Item); }\ninterface K8 extends P1, PS, PN {}\ninterface K9 extends P1, PN, PS {}\ninterface K10 extends PS, PN {}\ninterface K11 extends K10 {}";
        let out = rust(ir, &GenerateOptions::new());
        for k in ["K6", "K7", "K8", "K10"] {
            has(&out, &format!("#[wasm_bindgen(method, indexing_getter)] pub fn at(this: &{k}, key: &str) -> Option<Item>;"));
            has(&out, &format!("#[wasm_bindgen(method, indexing_getter)] pub fn at_with_i(this: &{k}, i: u32) -> Option<Item>;"));
            has(&out, &format!("#[wasm_bindgen(method, indexing_setter)] pub fn set_at(this: &{k}, key: &str, value: &Item);"));
            has(&out, &format!("#[wasm_bindgen(method, indexing_setter)] pub fn set_at_with_i(this: &{k}, i: u32, value: &Item);"));
        }
        has(&out, "#[wasm_bindgen(method, indexing_getter)] pub fn at(this: &K9, i: u32) -> Option<Item>;");
        has(&out, "#[wasm_bindgen(method, indexing_getter)] pub fn at_with_key(this: &K9, key: &str) -> Option<Item>;");
        // What one block declares the deref reaches.
        assert!(!out.contains("this: &K11"), "{out}");
    }

    #[test]
    fn element_access_a_member_is_found_in_place_of_is_declared_again() {
        let ir = "ir 1;\nclass Item {}\ninterface IP { @js(index) at(key: str): Item?; }\ninterface C extends IP { at(index: f64): Item?; }";
        let out = rust(ir, &GenerateOptions::new());
        has(
            &out,
            "#[wasm_bindgen(method)] pub fn at(this: &C, index: f64) -> Option<Item>;",
        );
        has(&out, "#[wasm_bindgen(method, indexing_getter)] pub fn at_index(this: &C, key: &str) -> Option<Item>;");
    }

    #[test]
    fn element_access_takes_no_rest_parameter() {
        let ir = "ir 1;\nclass C { @js(index) at(...k: arr<str>): Any; }";
        let ir = ts_gen_abi::text::parse(ir).unwrap();
        let (out, said) =
            crate::generate_from_ir(ir, None, |_| {}, &GenerateOptions::new()).unwrap();
        assert!(!out.contains("indexing_getter"), "{out}");
        let said = said.warnings.join("\n");
        assert!(
            said.contains("`C.at`: no binding for element access by a rest parameter; skipped"),
            "{said}"
        );
    }

    #[test]
    fn never_inside_a_type_is_any_value() {
        let ir = "ir 1;\nclass C { run(done: fn() -> never): (fn(f64) -> never) throws; wait(p: future<never>): arr<future<never>>; get stuck(): never; get pending(): future<never>; }\nget hang(): future<never>;";
        let out = rust(ir, &GenerateOptions::new());
        has(
            &out,
            "pub fn run(this: &C, done: &Function) -> Result<Function<fn(Number) -> JsValue>, JsValue>;",
        );
        has(&out, "pub fn wait(this: &C, p: &Promise) -> Vec<Promise>;");
        has(
            &out,
            "#[wasm_bindgen(method, getter)] pub fn stuck(this: &C) -> JsValue;",
        );
        has(&out, "pub fn pending(this: &C) -> Promise;");
        has(&out, "#[wasm_bindgen(getter)] pub fn hang() -> Promise;");
    }

    #[test]
    fn a_future_that_never_resolves_is_caught_though_it_never_rejects() {
        let ir = "ir 1;\nclass C { hang(): future<never, never>; }";
        let out = rust(ir, &GenerateOptions::new().errors_as_error(true));
        has(
            &out,
            "#[wasm_bindgen(method, catch)] pub async fn hang(this: &C) -> Result<(), ::js_sys::Error>;",
        );
        has(&out, "pub fn hang_promise(this: &C) -> Promise<Undefined>;");
        let promise = GenerateOptions::new()
            .errors_as_error(true)
            .promise_returns(PromiseReturns::Promise);
        has(
            &rust(ir, &promise),
            "#[wasm_bindgen(method, catch)] pub fn hang(this: &C) -> Promise<(), ::js_sys::Error>;",
        );
    }

    #[test]
    fn a_type_parameter_is_named_bare_and_not_by_a_path_ending_in_its_name() {
        use quote::quote;
        assert!(super::names(&quote! { &[T] }, "T"));
        assert!(super::names(&quote! { &a::b::C<T> }, "T"));
        assert!(!super::names(&quote! { &a::b::T<U> }, "T"));
        // An argument of the module's `C` infers no parameter `C`.
        let out = crate::rust(
            "ir 1;\nclass A<C, U> { new(p: \"m\".C, q: U); }\nmodule \"m\" { class C {} export { C }; }",
            &crate::GenerateOptions::new(),
        );
        assert!(
            out.contains(
                "pub fn new<U: ::wasm_bindgen::JsGeneric>(p: &m::C, q: &U) -> A<JsValue, U>;"
            ),
            "{out}"
        );
    }

    #[test]
    fn a_declared_type_is_not_read_as_the_type_parameter_named_like_it() {
        let ir = "ir 1;\nclass C2 {}\nf7<C2>(p0: .C2);\nf8<C2>(p0: C2, p1: .C2);\n\
                  class A<C2> extends .C2 { m(p0: .C2): C2; static s(p0: .C2); }";
        let out = rust(ir, &GenerateOptions::new());
        // No argument infers the parameter, so it is not declared.
        has(&out, "pub fn f7(p0: &C2);");
        has(
            &out,
            "pub fn f8<C2: ::wasm_bindgen::JsGeneric>(p0: &C2, p1: &self::C2);",
        );
        has(
            &out,
            "pub fn m<C2: ::wasm_bindgen::JsGeneric>(this: &A<C2>, p0: &self::C2) -> C2;",
        );
        has(&out, "pub fn s(p0: &self::C2);");
        has(&out, "extends = self :: C2 , extends = Object");
    }
}
