//! Function, tuple, typed array and nullable types, the built-in
//! containers, and how a slice parameter reaches JS.

use proc_macro2::TokenStream;
use quote::quote;
use ts_gen_abi::ir::{
    Class, ClassKind, FnType, JsEntries, JsEntry, Member, MemberKind, Param, Scalar, Type, TypeRef,
};
use ts_gen_abi::resolve::{Context, Location, Target, TypeDecl};

use crate::names::{ident, At};
use crate::types::{handle, Pos, Unbound};
use crate::Gen;

/// `base<args>`, or `base` alone where every argument is the `JsValue`
/// the container defaults to.
pub(crate) fn container(base: TokenStream, args: &[TokenStream]) -> TokenStream {
    match args.iter().all(is_js_value) {
        true => base,
        false => quote! { #base<#(#args),*> },
    }
}

pub(crate) fn is_js_value(t: &TokenStream) -> bool {
    t.to_string() == "JsValue"
}

/// Whether `name` is a sync iterator of the standard library, which is
/// `js_sys::Iterator`: the protocol, or an object the built-ins return.
fn is_lib_iterator(name: &str) -> bool {
    matches!(
        name,
        "Iterator"
            | "IterableIterator"
            | "IteratorObject"
            | "ArrayIterator"
            | "MapIterator"
            | "SetIterator"
    )
}

/// The position of a type inside a built-in container written at `pos`:
/// under mono an argument's string leaves take any string.
pub(crate) fn inside(pos: Pos, mono: bool) -> Pos {
    match pos {
        Pos::Arg | Pos::InnerArg | Pos::ElemArg if mono => Pos::InnerArg,
        _ => Pos::Inner,
    }
}

impl<'a> Gen<'a> {
    /// `fn(P…) -> R` as wasm-bindgen's typed `Function`. One with a rest
    /// parameter, or that states no type, is the untyped `Function`.
    pub(crate) fn function(
        &self,
        f: &FnType,
        cx: &Context<'_>,
        at: &At<'_>,
        pos: Pos,
    ) -> Result<TokenStream, Unbound> {
        let mut params = Vec::new();
        for p in f.params.iter().take(8) {
            params.push(self.ty(p, cx, at, Pos::Inner)?);
        }
        let ret = self.ty(&f.result, cx, at, Pos::Inner)?;
        let untyped = f.rest || params.iter().chain([&ret]).all(is_js_value);
        Ok(handle(
            match untyped {
                true => quote! { Function },
                false => quote! { Function<fn(#(#params),*) -> #ret> },
            },
            pos,
        ))
    }

    pub(crate) fn tuple(
        &self,
        elems: &[Type],
        cx: &Context<'_>,
        at: &At<'_>,
        pos: Pos,
    ) -> Result<TokenStream, Unbound> {
        let mut out = Vec::new();
        for e in elems {
            out.push(self.ty(e, cx, at, Pos::Inner)?);
        }
        Ok(handle(quote! { ArrayTuple<(#(#out,)*)> }, pos))
    }

    /// `T[]`, `*T[]` and `*mut T[]`: a slice of the element as an
    /// argument, a `Vec` read, and the typed array's class inside a type.
    pub(crate) fn typed_array(&self, t: &Type, pos: Pos) -> Result<TokenStream, Unbound> {
        let unbound = || format!("the type `{}`", ts_gen_abi::text::print_type(t));
        let (elem, mutable) = match t {
            Type::Vec(e) => (e, false),
            Type::View { elem, mutable } => (elem, *mutable),
            _ => return Err(unbound()),
        };
        // A view of a `buffer` is one of its bytes.
        let elem = match &**elem {
            Type::Buffer => &Type::Scalar(Scalar::U8),
            elem => elem,
        };
        // Rust has no `f16` to make a slice of, nor js-sys its array.
        let (Type::Scalar(s), Some(class)) = (elem, typed_array_class(elem)) else {
            return Err(unbound());
        };
        if *s == Scalar::F16 {
            return Err(unbound());
        }
        let class = ident(class);
        let elem = ident(s.name());
        Ok(match pos {
            Pos::Arg | Pos::Opt if mutable => quote! { &mut [#elem] },
            Pos::Arg | Pos::Opt => quote! { &[#elem] },
            Pos::Ret | Pos::RetJs => quote! { Vec<#elem> },
            _ => quote! { #class },
        })
    }

    /// `T?`, `T!` and `T?!` in the carrier of the position (CONVENTIONS.md,
    /// "Optional and nullable types").
    pub(crate) fn nullable(
        &self,
        t: &Type,
        cx: &Context<'_>,
        at: &At<'_>,
        pos: Pos,
    ) -> Result<TokenStream, Unbound> {
        let (core, undefined, null) = self.symbols.empties(t, cx);
        let mono = self.options.experimental_generic_mono;
        let exact = |inner: TokenStream| match (undefined, null) {
            (true, true) if mono => quote! { Nullable<Option<#inner>> },
            (true, true) => quote! { Option<Nullable<#inner>> },
            (_, true) => quote! { Nullable<#inner> },
            _ => quote! { Option<#inner> },
        };
        let top = self.top(&core, cx);
        match pos {
            Pos::Ret | Pos::RetJs => {
                let inner = self.ty(&core, cx, at, pos)?;
                Ok(match (top || self.any_enum(&core, cx), undefined && null) {
                    (true, _) => inner,
                    (_, true) => exact(inner),
                    _ => quote! { Option<#inner> },
                })
            }
            Pos::Arg | Pos::Opt if null => Err("a nullable parameter".into()),
            Pos::Arg | Pos::Opt => {
                // `None` would leave a type parameter to infer, and
                // `&JsValue` takes `undefined` itself.
                if top || self.open(&core, cx) {
                    return self.ty(&core, cx, at, Pos::Arg);
                }
                let inner = self.ty(&core, cx, at, Pos::Opt)?;
                Ok(quote! { Option<#inner> })
            }
            Pos::Param | Pos::ParamJs if mono => {
                let inner = self.ty(&core, cx, at, pos)?;
                // Any value is its own empty.
                Ok(match is_js_value(&inner) {
                    true => inner,
                    false => exact(inner),
                })
            }
            // Under mono an enum is an element with its empties, but for
            // a `null` alone, which is read as absent. So is a buffer's,
            // which is written as it is read.
            Pos::Elem | Pos::ElemArg
                if mono
                    && (self.is_enum(&core, cx)
                        || self.is_buffer(&core, cx)
                        || self.enum_union(&core, cx).is_some()) =>
            {
                let inner = match self.is_buffer(&core, cx) {
                    true => self.ty(&core, cx, at, Pos::Elem)?,
                    false => self.ty(&core, cx, at, pos)?,
                };
                Ok(match (pos, undefined) {
                    (Pos::Elem, false) => quote! { Option<#inner> },
                    _ => exact(inner),
                })
            }
            Pos::Param | Pos::ParamJs | Pos::Inner | Pos::InnerArg | Pos::Elem | Pos::ElemArg => {
                let inner = self.ty(&core, cx, at, Pos::Inner)?;
                Ok(match (is_js_value(&inner), null) {
                    (true, _) => inner,
                    (_, true) => quote! { JsNullable<#inner> },
                    _ => quote! { JsOption<#inner> },
                })
            }
        }
    }

    /// The value of a `Promise` the caller receives: under mono it is
    /// awaited through `FromWasmAbi`, so an empty reads in its carrier.
    pub(crate) fn promised(
        &self,
        value: &Type,
        cx: &Context<'_>,
        at: &At<'_>,
        pos: Pos,
    ) -> Result<TokenStream, Unbound> {
        let mono = self.options.experimental_generic_mono;
        let (core, undefined, null) = self.symbols.empties(value, cx);
        let read = mono && matches!(pos, Pos::Ret | Pos::RetJs) && (undefined || null);
        if !read {
            return self.ty(value, cx, at, inside(pos, mono));
        }
        let inner = self.ty(&core, cx, at, Pos::Inner)?;
        Ok(match (is_js_value(&inner), undefined && null) {
            (true, _) => inner,
            (_, true) => quote! { Nullable<Option<#inner>> },
            _ => quote! { Option<#inner> },
        })
    }

    pub(crate) fn is_type_param(&self, t: &Type, cx: &Context<'_>) -> bool {
        let Type::Named(r) = t else {
            return false;
        };
        matches!(self.symbols.resolve(&r.path, cx), Some(Target::TypeParam))
    }

    /// Whether the class at `loc` is the producer's `Record`: a global
    /// interface of index access alone, which is an `Object` of its values.
    pub(crate) fn is_record(&self, loc: &Location, c: &Class) -> bool {
        let global = loc.module.is_none() && loc.path.len() == 1;
        let index = |m: &ts_gen_abi::ir::Member| m.meta.attrs.js.contains(&JsEntry::Index);
        global
            && matches!(c.name.as_str(), "Record" | "NumberRecord")
            && c.kind == ClassKind::Interface
            && !c.members.is_empty()
            && c.members.iter().all(index)
    }

    /// Whether the lib's enum at `loc` is one type of `js_sys`, which
    /// nothing reads the arms of: `IteratorResult`, its `IteratorNext`.
    pub(crate) fn lib_whole(&self, loc: &Location, lib: bool) -> bool {
        lib && loc.module.is_none() && loc.path == ["IteratorResult"]
    }

    /// A type the generator binds as a built-in container or protocol,
    /// whatever declares it: the iterators, `ArrayLike`, a `Record`.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn built_in(
        &self,
        loc: &Location,
        decl: TypeDecl<'_>,
        lib: bool,
        r: &TypeRef,
        cx: &Context<'_>,
        at: &At<'_>,
        pos: Pos,
    ) -> Option<Result<TokenStream, Unbound>> {
        let (name, params) = match (decl, &loc.module, &loc.path[..]) {
            (TypeDecl::Class(c), None, [name]) if lib || self.is_record(loc, c) => {
                (name.as_str(), c.tparams.len())
            }
            (TypeDecl::Enum(_), None, [name]) if self.lib_whole(loc, lib) => (name.as_str(), 0),
            _ => return None,
        };
        let base = match name {
            "IteratorResult" => quote! { IteratorNext },
            "ArrayLike" => quote! { Array },
            name if is_lib_iterator(name) => quote! { Iterator },
            "AsyncIterator" | "AsyncIterableIterator" | "AsyncIteratorObject" => {
                quote! { AsyncIterator }
            }
            "Set" => quote! { Set },
            "Map" => quote! { Map },
            "Record" | "NumberRecord" => quote! { Object },
            "Iterable" | "AsyncIterable" => return Some(Ok(handle(quote! { JsValue }, pos))),
            "ArrayBufferView" => {
                return Some(Ok(match pos {
                    Pos::Arg | Pos::Opt => quote! { &Object },
                    _ => quote! { Uint8Array },
                }))
            }
            _ => return None,
        };
        let inner = match name {
            "Record" | "NumberRecord" => Pos::Inner,
            _ => inside(pos, self.options.experimental_generic_mono),
        };
        let mut args = Vec::new();
        for i in 0..params {
            args.push(match r.args.get(i) {
                Some(a) => match self.ty(a, cx, at, inner) {
                    Ok(a) => a,
                    Err(why) => return Some(Err(why)),
                },
                None => quote! { JsValue },
            });
        }
        Some(Ok(handle(container(base, &args), pos)))
    }

    /// What makes a reference to `c` iterable: an `IntoIterator` over
    /// what its `[Symbol.iterator]()` returns, a tuple item as Rust's.
    /// `into_iter` has no `Result` to return, so where the public
    /// binding catches, a private one that doesn't is its import.
    /// `path` is the type with its parameters, declared as `generics`.
    pub(crate) fn iterable(
        &self,
        c: &Class,
        path: &TokenStream,
        generics: &[TokenStream],
        at: &At<'_>,
    ) -> Option<(Option<TokenStream>, TokenStream)> {
        let cx = &at.cx().with_class(c);
        let m = c.members.iter().find(|m| is_iterator(m))?;
        let Type::Named(r) = &m.result else {
            return None;
        };
        let lib = self.symbols.lib_of(&r.path, cx).is_some();
        let name = r.path.segments.last().filter(|_| lib)?;
        if !is_lib_iterator(name) {
            return None;
        }
        let iter = self.ty(&m.result, cx, at, Pos::Ret).ok()?;
        let any = Type::Any;
        let elem = r.args.first().unwrap_or(&any);
        let (read, tuple): (&[Type], bool) = match elem {
            Type::Tuple(elems) | Type::TupleBox(elems) => (elems, true),
            elem => (std::slice::from_ref(elem), false),
        };
        let mut types = Vec::new();
        for t in read {
            types.push(self.ty(t, cx, at, Pos::Inner).ok()?);
        }
        // What js-sys asks of a type it reads out of the iterator, with
        // and without `js_sys_unstable_apis`.
        let open = |t: &&TokenStream| {
            c.tparams
                .iter()
                .any(|p| crate::callables::names(t, &p.name))
        };
        let bounds = types.iter().filter(open).map(|t| {
            quote! { #t: ::wasm_bindgen::JsGeneric + ::wasm_bindgen::convert::FromWasmAbi }
        });
        let bounds: Vec<TokenStream> = bounds.collect();
        let bounds = (!bounds.is_empty()).then(|| quote! { where #(#bounds),* });
        // The gates read a method as one of the type it is stated to be
        // called on, and by its name where none is (`gates.rs`): each
        // receiver here is typed, so none is taken for the class's own.
        let (item, value) = match tuple {
            true => {
                let item = quote! { (#(#types),*) };
                let value = quote! { ArrayTuple::<#item>::into_tuple(next.value()) };
                (item, value)
            }
            false => (types[0].clone(), quote! { next.value() }),
        };
        // Another member of the name is the `iterator()` of the type.
        let named = |o: &Member| !is_iterator(o) && crate::overloads::js_name(o) == "iterator";
        let private = m.throws.is_some() || c.members.iter().any(named);
        let method = match private {
            true => quote! { __iterator },
            false => quote! { iterator },
        };
        let declared = (!generics.is_empty()).then(|| quote! { <#(#generics),*> });
        let import = private.then(|| {
            quote! {
                #[wasm_bindgen(method, js_name = "[Symbol.iterator]")]
                fn __iterator #declared(this: &#path) -> #iter;
            }
        });
        let item_impl = quote! {
            impl<'a, #(#generics),*> ::core::iter::IntoIterator for &'a #path #bounds {
                type Item = #item;
                type IntoIter = ::core::iter::Scan<
                    ::core::iter::Repeat<()>,
                    #iter,
                    fn(&mut #iter, ()) -> Option<#item>,
                >;
                fn into_iter(self) -> Self::IntoIter {
                    let read = |iter: &mut #iter, ()| {
                        let next: IteratorNext<_> = match iter.next() {
                            Ok(next) => next,
                            Err(e) => ::wasm_bindgen::throw_val(e),
                        };
                        match next.done() {
                            true => None,
                            false => Some(#value),
                        }
                    };
                    ::core::iter::Iterator::scan(::core::iter::repeat(()), self.#method(), read)
                }
            }
        };
        Some((import, item_impl))
    }

    /// How a slice argument of the type `t` reaches JS, as the attribute
    /// of its argument: a number list as a fresh `Array`, a typed array's
    /// copy as a fresh typed array, a view as one of linear memory.
    /// `copied` is a view the callee is given a copy of: an unshared one
    /// of a shared memory.
    pub(crate) fn slice_mode(
        &self,
        t: &Type,
        copied: bool,
        cx: &Context<'_>,
    ) -> Option<TokenStream> {
        let mono = self.options.experimental_generic_mono;
        let (core, ..) = self.symbols.empties(t, cx);
        let mode = match &core {
            Type::View { .. } if copied => "copy",
            Type::View { .. } => "view",
            Type::Vec(_) => "copy",
            Type::Buffer if mono => "copy",
            Type::Array(elem) | Type::ArrBox(elem) => {
                let elem = self.symbols.head(elem, cx);
                let numeric = match &elem {
                    Type::Scalar(s) | Type::ScalarBox(s) => *s != Scalar::Bool,
                    Type::Lit(
                        ts_gen_abi::ir::Literal::Int(_) | ts_gen_abi::ir::Literal::Float(_),
                    ) => true,
                    Type::Named(r) => match self.symbols.resolve(&r.path, cx) {
                        // A key is its string.
                        Some(Target::TypeParam) => {
                            mono && !ts_gen_abi::keyed::is_key(&self.symbols, &elem, cx)
                        }
                        Some(Target::Decl(loc, TypeDecl::Enum(e))) => {
                            let lib = self.symbols.lib_of(&r.path, cx);
                            // Under mono the numbers an enum holds are
                            // its type, and ones none holds are numbers.
                            self.number_enum(loc, lib, e)
                                || !mono
                                    && self.carried(loc, lib, e) == Some(Type::Scalar(Scalar::F64))
                        }
                        _ => false,
                    },
                    _ => false,
                };
                numeric.then_some("array")?
            }
            _ => return None,
        };
        Some(quote! { #[wasm_bindgen(slice = #mode)] })
    }

    /// The memories an `@js(unshared)` view of `params` is bound for,
    /// each with its `cfg`: one binding for all where there is none, and
    /// no shared one for a view the callee writes, whose copy's writes
    /// would never reach the slice.
    pub(crate) fn memories(&self, params: &[Param]) -> Vec<(bool, TokenStream)> {
        let views = || params.iter().filter(|p| p.unshared);
        let view = |p: &Param| matches!(p.ty, Type::View { .. });
        if !views().any(view) {
            return vec![(false, quote! {})];
        }
        let mut out = vec![(false, quote! { #[cfg(not(target_feature = "atomics"))] })];
        let written = |p: &Param| matches!(p.ty, Type::View { mutable: true, .. });
        if !views().any(written) {
            out.push((true, quote! { #[cfg(target_feature = "atomics")] }));
        }
        out
    }
}

/// Whether `m` is the `[Symbol.iterator]()` of its type.
pub(crate) fn is_iterator(m: &Member) -> bool {
    m.meta.attrs.js.symbol() == Some("iterator")
        && matches!(m.kind, MemberKind::Method(_))
        && !m.is_static
        && m.params.is_empty()
        && m.tparams.is_empty()
}

/// The JS class of the typed array of `elem`.
fn typed_array_class(elem: &Type) -> Option<&'static str> {
    match elem {
        Type::Scalar(s) => s.typed_array(),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use crate::{rust, GenerateOptions};

    fn mono() -> GenerateOptions {
        GenerateOptions::new().experimental_generic_mono(true)
    }

    /// The bindings of `members` in a class `C`, beside a class `A` and an
    /// interface `H<T>`.
    fn class(members: &str, options: &GenerateOptions) -> String {
        let ir = format!(
            "ir 1;\nclass A {{}}\ninterface H<T> {{ get v(): T; }}\nclass C {{ {members} }}"
        );
        rust(&ir, options)
    }

    #[track_caller]
    fn has(out: &str, item: &str) {
        assert!(out.contains(item), "no `{item}` in:\n{out}");
    }

    #[test]
    fn a_type_argument_read_as_any_value_is_its_own_empty() {
        let ir = "ir 1;\nenum Value { Number(f64); Text(str); }\ninterface H<T> { get v(): T; }\nclass C { a(): H<Value?>; b(): H<Any?>; c(x: H<Value?>); }";
        let out = rust(ir, &mono());
        has(&out, "pub fn a(this: &C) -> H;");
        has(&out, "pub fn b(this: &C) -> H;");
        has(&out, "pub fn c<T>(this: &C, x: &H<T>)");
    }

    #[test]
    fn a_function_type_is_a_typed_function() {
        let out = class(
            "f(x: fn(f64, str) -> bool): fn(A) -> A; g(x: fn(A?, A!) -> A?!); h(x: fn());",
            &GenerateOptions::new(),
        );
        has(&out, "pub fn f(this: &C, x: &Function<fn(Number, JsString) -> Boolean>) -> Function<fn(A) -> A>;");
        has(
            &out,
            "x: &Function<fn(JsOption<A>, JsNullable<A>) -> JsNullable<A>>",
        );
        has(&out, "pub fn h(this: &C, x: &Function<fn() -> Undefined>);");
    }

    #[test]
    fn a_function_type_without_types_or_with_a_rest_is_untyped() {
        let out = class(
            "f(x: fn(Any) -> Any); g(x: fn(str, ...arr<f64>));",
            &GenerateOptions::new(),
        );
        has(&out, "pub fn f(this: &C, x: &Function);");
        has(&out, "pub fn g(this: &C, x: &Function);");
    }

    #[test]
    fn a_function_type_keeps_eight_parameters() {
        let out = class(
            "f(x: fn(f64, f64, f64, f64, f64, f64, f64, f64, str));",
            &GenerateOptions::new(),
        );
        assert!(!out.contains("JsString"), "{out}");
    }

    #[test]
    fn a_once_callback_is_skipped() {
        let ir = ts_gen_abi::text::parse("ir 1;\nclass C { f(@once x: fn()); }").unwrap();
        let (out, diagnostics) =
            crate::generate_from_ir(ir, None, |_| {}, &GenerateOptions::new()).unwrap();
        assert!(!out.contains("pub fn f"), "{out}");
        let skipped = "`C.f`: no binding for the `@once` parameter `x`; skipped";
        assert_eq!(diagnostics.warnings, [skipped]);
    }

    #[test]
    fn a_tuple_is_an_array_tuple() {
        let out = class("f(x: (str, f64)): (str, A);", &mono());
        has(&out, "x: &ArrayTuple<(JsString, Number)>");
        has(&out, "-> ArrayTuple<(JsString, A)>;");
    }

    #[test]
    fn a_tuple_of_one_keeps_its_comma() {
        // `(T)` is `T` in Rust, which is no `JsTuple`.
        let out = class("f(x: (str,)): (A,);", &GenerateOptions::new());
        has(&out, "x: &ArrayTuple<(JsString,)>");
        has(&out, "-> ArrayTuple<(A,)>;");
    }

    #[test]
    fn a_bigint_is_a_handle() {
        let out = class("f(x: bigint): arr<bigint>;", &GenerateOptions::new());
        has(&out, "pub fn f(this: &C, x: &BigInt) -> Vec<BigInt>;");
    }

    #[test]
    fn a_typed_array_is_a_copied_slice() {
        let out = class(
            "f(x: u8[]): f32[]; g(x: arr<u8[]>): future<i64[]>;",
            &GenerateOptions::new(),
        );
        has(
            &out,
            "pub fn f(this: &C, #[wasm_bindgen(slice = \"copy\")] x: &[u8]) -> Vec<f32>;",
        );
        has(
            &out,
            "pub fn g_promise(this: &C, x: &[Uint8Array]) -> Promise<BigInt64Array>;",
        );
    }

    #[test]
    fn a_view_is_a_slice_of_linear_memory() {
        let out = class("f(x: *u8[]); g(x: *mut f64[]);", &GenerateOptions::new());
        has(
            &out,
            "pub fn f(this: &C, #[wasm_bindgen(slice = \"view\")] x: &[u8]);",
        );
        has(
            &out,
            "pub fn g(this: &C, #[wasm_bindgen(slice = \"view\")] x: &mut [f64]);",
        );
    }

    #[test]
    fn an_unshared_view_is_a_copy_of_shared_memory() {
        let out = class(
            "f(@js(unshared) x: *u8[]); g(@js(unshared) x: *mut u8[]);",
            &GenerateOptions::new(),
        );
        has(&out, "#[cfg(not(target_feature = \"atomics\"))]\n    #[wasm_bindgen(method)]\n    pub fn f(this: &C, #[wasm_bindgen(slice = \"view\")] x: &[u8]);");
        has(&out, "#[cfg(target_feature = \"atomics\")]\n    #[wasm_bindgen(method)]\n    pub fn f(this: &C, #[wasm_bindgen(slice = \"copy\")] x: &[u8]);");
        has(
            &out,
            "#[cfg(not(target_feature = \"atomics\"))]\n    #[wasm_bindgen(method)]\n    pub fn g(",
        );
        assert_eq!(out.matches("pub fn g(").count(), 1, "{out}");
    }

    #[test]
    fn an_unshared_view_of_a_setter_is_a_copy_of_shared_memory() {
        let out = class("set v(@js(unshared) x: *u8[]);", &GenerateOptions::new());
        has(&out, "#[cfg(not(target_feature = \"atomics\"))]\n    #[wasm_bindgen(method, setter)]\n    pub fn set_v(this: &C, #[wasm_bindgen(slice = \"view\")] val: &[u8]);");
        has(&out, "#[cfg(target_feature = \"atomics\")]\n    #[wasm_bindgen(method, setter)]\n    pub fn set_v(this: &C, #[wasm_bindgen(slice = \"copy\")] val: &[u8]);");
    }

    #[test]
    fn a_number_list_reaches_js_as_an_array() {
        let ir = "ir 1;\nenum Level: i32 { Low = 1; High = 2; }\nclass C { f<T>(a: arr<f64>, b: arr<str>, c: arr<Level>, d: arr<T>, e: arr<u16>?, z: f64); }";
        let erased = rust(ir, &GenerateOptions::new());
        has(&erased, "#[wasm_bindgen(slice = \"array\")] a: &[f64]");
        has(&erased, "b: &[String]");
        has(&erased, "d: &[T]");
        has(
            &erased,
            "#[wasm_bindgen(slice = \"array\")] e: Option<&[u16]>",
        );
        let mono = rust(ir, &mono());
        has(&mono, "b: &[impl ::wasm_bindgen::JsStringLike]");
        has(&mono, "#[wasm_bindgen(slice = \"array\")] d: &[T]");
    }

    #[test]
    fn numbers_no_enum_holds_reach_js_as_an_array_under_mono() {
        let ir = "ir 1;\nenum Wide: i64 { A = 5; B = 4294967296; }\nenum Small: i32 { A = 1; B = 2; }\nf(a: arr<Wide>, b: arr<Wide>?, c: arr<Small>);";
        for options in [GenerateOptions::new(), mono()] {
            let out = rust(ir, &options);
            has(&out, "#[wasm_bindgen(slice = \"array\")] a: &[f64]");
            has(&out, "#[wasm_bindgen(slice = \"array\")] b: Option<&[f64]>");
        }
        has(&rust(ir, &mono()), "c: &[Small]");
    }

    #[test]
    fn numbers_that_are_no_integers_reach_js_as_an_array_under_mono() {
        let ir = "ir 1;\nenum Ratio { 0.5; -0.5; }\nf(a: arr<Ratio>, b: arr<Ratio>?);";
        for options in [GenerateOptions::new(), mono()] {
            let out = rust(ir, &options);
            has(&out, "#[wasm_bindgen(slice = \"array\")] a: &[f64]");
            has(&out, "#[wasm_bindgen(slice = \"array\")] b: Option<&[f64]>");
        }
    }

    #[test]
    fn a_list_of_number_arms_beside_any_other_is_no_array_of_numbers() {
        let ir = "ir 1;\nenum Open { 0.5; @fallback Unknown; }\nenum Odd { 0.5; Plain; }\n\
                  f(a: arr<Open>, b: arr<Odd>);";
        for options in [GenerateOptions::new(), mono()] {
            let out = rust(ir, &options);
            assert!(!out.contains("slice = \"array\""), "{out}");
        }
    }

    #[test]
    fn a_scalar_is_rusts_and_a_js_number_inside_a_handle() {
        let out = class(
            "f(a: u16, b: i64, c: u53, d: i53, e: f16): future<u32?>; g(a: arr<arr<i64>>, b: future<u8>): arr<u8?>;",
            &GenerateOptions::new(),
        );
        has(&out, "a: u16");
        has(&out, "b: i64");
        has(&out, "c: ::wasm_bindgen::SafeInteger<u64>");
        has(&out, "d: ::wasm_bindgen::SafeInteger<i64>");
        has(&out, "e: f64");
        has(&out, "-> Result<Option<u32>, JsValue>;");
        has(&out, "-> Promise<JsOption<Number>>;");
        has(&out, "pub fn g(this: &C, a: &[Array<BigInt>], b: &Promise<Number>) -> Vec<JsOption<Number>>;");
    }

    #[test]
    fn a_read_takes_option_and_both_empties_nest() {
        let members = "a(): str?; b(): A!; c(): str?!; d(): Any?; e(): arr<str>?;";
        let erased = class(members, &GenerateOptions::new());
        has(&erased, "pub fn a(this: &C) -> Option<String>;");
        has(&erased, "pub fn b(this: &C) -> Option<A>;");
        has(&erased, "pub fn c(this: &C) -> Option<Nullable<String>>;");
        has(&erased, "pub fn d(this: &C) -> JsValue;");
        has(&erased, "pub fn e(this: &C) -> Option<Vec<String>>;");
        let mono = class(members, &mono());
        has(&mono, "pub fn c(this: &C) -> Nullable<Option<String>>;");
        has(
            &mono,
            "pub fn c_js_string(this: &C) -> Nullable<Option<JsString>>;",
        );
    }

    #[test]
    fn an_empty_inside_a_type_is_a_js_carrier() {
        let members = "f(a: arr<A?>, b: future<A!>, c: H<str?!>, d: H<Any?>): arr<A!>;";
        let erased = class(members, &GenerateOptions::new());
        has(&erased, "a: &[JsOption<A>]");
        has(&erased, "b: &Promise<JsNullable<A>>");
        has(&erased, "c: &H<JsNullable<JsString>>");
        // `JsValue` holds the empty, and a parameter hoists it.
        has(&erased, "d: &H<T>,");
        has(&erased, "-> Vec<JsNullable<A>>;");
        let mono = class(members, &mono());
        has(&mono, "c: &H<Nullable<Option<String>>>");
    }

    #[test]
    fn a_promise_read_under_mono_holds_the_read_carrier() {
        let out = class("f(): future<str!>; get p(): future<A?>;", &mono());
        has(
            &out,
            "pub fn f_promise(this: &C) -> Promise<Option<JsString>>;",
        );
        has(&out, "pub fn p(this: &C) -> Promise<Option<A>>;");
    }

    #[test]
    fn an_undefined_that_cannot_be_omitted_is_an_option() {
        let members = "f<T>(a: str?, b: A?, c: f64?, d: Any?, e: T?, z: f64);";
        let erased = class(members, &GenerateOptions::new());
        has(&erased, "a: Option<&str>");
        has(&erased, "b: Option<&A>");
        has(&erased, "c: Option<f64>");
        has(&erased, "d: &JsValue");
        has(&erased, "e: &T");
        let mono = class(members, &mono());
        has(&mono, "a: Option<&str>");
        has(&mono, "e: T,");
    }

    #[test]
    fn the_iterators_and_array_like_are_js_syss() {
        let ir = "ir 1;\nwith std;\nclass C { f(a: IterableIterator<str>, b: ArrayLike<Any>, c: Iterable<str>, d: Map<str, Any>, e: Set<Any>): AsyncIterableIterator<(str, f64)>; }";
        let erased = rust(ir, &GenerateOptions::new());
        has(&erased, "a: &Iterator<JsString>");
        has(&erased, "b: &Array,");
        has(&erased, "c: &JsValue");
        has(&erased, "d: &Map<JsString, JsValue>");
        has(&erased, "e: &Set,");
        has(&erased, "-> AsyncIterator<ArrayTuple<(JsString, Number)>>;");
        let mono = rust(ir, &mono());
        has(&mono, "a: &Iterator<impl ::wasm_bindgen::JsStringLike>");
    }

    #[test]
    fn a_record_is_an_object_of_its_values() {
        let ir = "ir 1;\ninterface Record<V> { @js(index) at(key: str): V?; @js(index) setAt(key: str, value: V); }\nclass C { f(a: Record<str>, b: Record<Any>): Record<C?>; }";
        let out = rust(ir, &GenerateOptions::new());
        assert!(!out.contains("pub type Record"), "{out}");
        has(
            &out,
            "pub fn f(this: &C, a: &Object<JsString>, b: &Object) -> Object<JsOption<C>>;",
        );
    }

    #[test]
    fn a_symbol_iterator_makes_a_reference_iterable() {
        let ir = "ir 1;\nclass R<T> { @js(symbol = iterator) iterator(): IterableIterator<Tuple<str, T>> throws; }";
        let out = rust(ir, &GenerateOptions::new());
        has(&out, "#[wasm_bindgen(method, catch, js_name = \"[Symbol.iterator]\")]\n    pub fn iterator<T: ::wasm_bindgen::JsGeneric>(");
        has(
            &out,
            ") -> Result<Iterator<ArrayTuple<(JsString, T)>>, JsValue>;",
        );
        has(
            &out,
            "impl<'a, T: ::wasm_bindgen::JsGeneric> ::core::iter::IntoIterator for &'a R<T>",
        );
        has(
            &out,
            "T: ::wasm_bindgen::JsGeneric + ::wasm_bindgen::convert::FromWasmAbi,",
        );
        has(&out, "type Item = (JsString, T);");
        has(
            &out,
            "let read = |iter: &mut Iterator<ArrayTuple<(JsString, T)>>, ()| {",
        );
        has(&out, "let next: IteratorNext<_> = match iter.next() {");
        has(
            &out,
            "false => Some(ArrayTuple::<(JsString, T)>::into_tuple(next.value())),",
        );
        // The public binding catches, so a private one is iterated.
        has(&out, "#[wasm_bindgen(method, js_name = \"[Symbol.iterator]\")]\n    fn __iterator<T: ::wasm_bindgen::JsGeneric>(this: &R<T>)");
        let scan =
            "::core::iter::Iterator::scan(::core::iter::repeat(()), self.__iterator(), read)";
        has(&out, scan);
        let out = rust(ir, &mono());
        has(
            &out,
            "fn __iterator<T>(this: &R<T>) -> Iterator<ArrayTuple<(JsString, T)>>;",
        );
        has(&out, scan);
    }

    #[test]
    fn a_method_named_iterator_is_not_what_a_reference_iterates() {
        let ir = "ir 1;\nclass C { iterator(): f64; @js(symbol = iterator) iterator2(): Iterator<str>; }";
        let out = rust(ir, &GenerateOptions::new());
        has(&out, "pub fn iterator(this: &C) -> f64;");
        has(&out, "fn __iterator(this: &C) -> Iterator<JsString>;");
        has(
            &out,
            "::core::iter::Iterator::scan(::core::iter::repeat(()), self.__iterator(), read)",
        );
    }

    #[test]
    fn a_typed_array_of_f16_has_no_binding() {
        let ir = "ir 1;\nclass C { a(v: f16[]); b(v: *mut f16[]); c(): f16[]; d(v: arr<f16[]>); e(v: f32[]); }";
        let said = crate::warnings(ir, &GenerateOptions::new());
        for (m, t) in [
            ("a", "f16[]"),
            ("b", "*mut f16[]"),
            ("c", "f16[]"),
            ("d", "f16[]"),
        ] {
            let line = format!("`C.{m}`: no binding for the type `{t}`; skipped");
            assert!(said.contains(&line), "no `{line}` in:\n{said}");
        }
        let out = rust(ir, &GenerateOptions::new());
        assert!(
            out.contains("pub fn e(this: &C, #[wasm_bindgen(slice = \"copy\")] v: &[f32]);"),
            "{out}"
        );
        assert!(
            !out.contains("fn a(") && !out.contains("Float16Array"),
            "{out}"
        );
    }

    #[test]
    fn a_list_of_boxed_strings_or_of_an_alias_of_one_is_a_list_of_strings() {
        let ir = "ir 1;\ntype Name = str;\nf(a: arr<Str>): arr<Str>;\ng(a: arr<Name>): Arr<Name>;";
        let out = rust(ir, &mono());
        has(
            &out,
            "pub fn f(a: &[impl ::wasm_bindgen::JsStringLike]) -> Vec<String>;",
        );
        has(
            &out,
            "pub fn f_js_string(a: &[impl ::wasm_bindgen::JsStringLike]) -> Array<JsString>;",
        );
        has(
            &out,
            "pub fn g(a: &[impl ::wasm_bindgen::JsStringLike]) -> Vec<String>;",
        );
        has(
            &out,
            "pub fn g_js_string(a: &[impl ::wasm_bindgen::JsStringLike]) -> Array<JsString>;",
        );
    }

    #[test]
    fn a_buffer_element_that_can_be_empty_is_its_enum_in_the_carrier_under_mono() {
        let ir =
            "ir 1;\nr(): arr<buffer?>;\nn(): arr<buffer?!>;\nw(p: arr<buffer?>, q: arr<buffer!>);";
        let out = rust(ir, &mono());
        has(&out, "pub fn r() -> Vec<Option<Buffer>>;");
        has(&out, "pub fn n() -> Vec<Nullable<Option<Buffer>>>;");
        has(
            &out,
            "pub fn w(p: &[Option<Buffer>], q: &[Nullable<Buffer>]);",
        );
        let out = rust(ir, &GenerateOptions::new());
        has(&out, "pub fn r() -> Vec<JsValue>;");
    }

    #[test]
    fn an_enum_element_that_can_be_empty_is_in_the_carrier_under_mono_and_any_value_without() {
        let ir = "ir 1;\nenum U { Flag(bool); Number(f64); }\n\
                  b(p: arr<U?>, q: arr<U!>, r: arr<U?!>);\nc(): arr<U?>;\nd(): arr<U!>;\ne(): arr<U?!>;";
        let out = rust(ir, &mono());
        has(
            &out,
            "pub fn b(p: &[Option<U>], q: &[Nullable<U>], r: &[Nullable<Option<U>>]);",
        );
        has(&out, "pub fn c() -> Vec<Option<U>>;");
        // A `null` alone is read as absent.
        has(&out, "pub fn d() -> Vec<Option<U>>;");
        has(&out, "pub fn e() -> Vec<Nullable<Option<U>>>;");
        let out = rust(ir, &GenerateOptions::new());
        has(
            &out,
            "pub fn b(p: &[JsValue], q: &[JsValue], r: &[JsValue]);",
        );
        has(&out, "pub fn c() -> Vec<JsValue>;");
    }

    #[test]
    fn an_optional_list_takes_a_null_element_as_a_list_given_does_under_mono() {
        let ir =
            "ir 1;\nenum Level: i32 { Low = 1; High = 2; }\nenum U { Flag(bool); Number(f64); }\n\
                  a(p: arr<buffer!>?, q: arr<Level!>?, s: arr<U!>?, t: arr<str!>?, z: f64);";
        let out = rust(ir, &mono());
        has(
            &out,
            "p: Option<&[Nullable<Buffer>]>,\n        q: Option<&[Nullable<Level>]>,\n        s: Option<&[Nullable<U>]>,\n        t: Option<&[JsNullable<JsString>]>,",
        );
    }
}
