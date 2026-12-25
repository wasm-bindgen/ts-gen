//! `buffer`: an `ArrayBuffer` or a view of one in JS, and bytes in Rust
//! (CONVENTIONS.md, "Buffers").
//!
//! An argument is one arm under mono, which takes either class or the
//! bytes, and without it an arm per class and one for the bytes. A
//! callable's own result is read as its bytes through a wrapper, beside
//! a twin that keeps the handle.

use proc_macro2::TokenStream;
use quote::quote;
use ts_gen_abi::ir::{Bound, Member, Param, Path, Scalar, Type, TypeParam, TypeRef};
use ts_gen_abi::resolve::Context;

use crate::calls::Position;
use crate::names::{cased, At};
use crate::naming::{rustify, Kind};
use crate::overloads::{Arm, Given};
use crate::types::{handle, Pos, Unbound};
use crate::Gen;

/// A result read as bytes: what stands in for the value in the import
/// and in its `_js_buffer` twin, and the bytes of the import's `v`.
#[derive(Clone)]
pub(crate) struct Bytes {
    pub import: TokenStream,
    pub handle: TokenStream,
    pub read: TokenStream,
}

fn global(name: &str) -> Type {
    Type::Named(TypeRef {
        path: Path::rooted([name]),
        args: Vec::new(),
    })
}

fn bytes() -> Type {
    Type::Vec(Box::new(Type::Scalar(Scalar::U8)))
}

impl<'a> Gen<'a> {
    pub(crate) fn is_buffer(&self, t: &Type, cx: &Context<'_>) -> bool {
        let (core, ..) = self.symbols.empties(t, cx);
        self.symbols.head(&core, cx) == Type::Buffer
    }

    /// Whether `t` is any view of an `ArrayBuffer`, which Rust takes as
    /// an `Object` and names a typed array.
    pub(crate) fn is_view(&self, t: &Type, cx: &Context<'_>) -> bool {
        let Type::Named(r) = t else {
            return false;
        };
        r.path.segments == ["ArrayBufferView"] && self.symbols.lib_of(&r.path, cx).is_some()
    }

    /// The Rust type of a parameter of the IR type `t`, of a setter or
    /// of a helper that calls one, where `t` is an `ArrayBufferView`: any
    /// typed array, by reference. Its type is a parameter of the
    /// function, added to `declared` under the first of `T, U, V, …`
    /// that names nothing in `cx` (CONVENTIONS.md, "ABV widening
    /// synthetics").
    pub(crate) fn typed_array_of(
        &self,
        t: &Type,
        cx: &Context<'_>,
        declared: &mut Vec<TypeParam>,
    ) -> Option<TokenStream> {
        let letter = |i: usize| {
            let letter = b"TUVWXYZABCDEFGHIJKLMNOPQRS"[i % 26] as char;
            match i / 26 {
                0 => letter.to_string(),
                n => format!("{letter}{}", n + 1),
            }
        };
        // A name is free where no parameter in scope is it in Rust.
        let free = |name: &String| {
            let named = self.symbols.resolve(&Path::new([name]), cx).is_some();
            let is = |other: &str| rustify(Kind::Type, other) == *name;
            let scope = cx.tparams.iter().copied();
            !named
                && !scope
                    .chain(declared.iter().map(|p| p.name.as_str()))
                    .any(is)
        };
        let name = (0..)
            .map(letter)
            .find(free)
            .filter(|_| self.is_view(t, cx))?;
        let id = cased(Kind::Type, &name);
        declared.push(TypeParam {
            name,
            bound: Some(Bound::Subtype(t.clone())),
            default: None,
        });
        Some(quote! { &#id })
    }

    /// How a helper declares `params`, the typed arrays it passes on,
    /// and under mono the reference ABI its import states of each.
    pub(crate) fn typed_array_generics(&self, params: &[TypeParam]) -> (TokenStream, TokenStream) {
        let ids: Vec<syn::Ident> = params.iter().map(|p| cased(Kind::Type, &p.name)).collect();
        match (ids.is_empty(), self.options.experimental_generic_mono) {
            (true, _) => (quote! {}, quote! {}),
            (_, false) => (quote! { <#(#ids: ::js_sys::TypedArray),*> }, quote! {}),
            (_, true) => (
                quote! { <#(#ids: ::js_sys::TypedArray),*> },
                quote! { where #(#ids: ::wasm_bindgen::convert::RefIntoWasmAbi),* },
            ),
        }
    }

    /// The Rust type of a `buffer` at `pos`, where no arm or wrapper
    /// stands for it: the two classes as an enum where one is read, and
    /// under mono anything that is a buffer where one is given.
    pub(crate) fn buffer(&self, pos: Pos) -> Result<TokenStream, Unbound> {
        let mono = self.options.experimental_generic_mono;
        match pos {
            Pos::Arg | Pos::Opt | Pos::ElemArg if mono => {
                Ok(quote! { impl ::js_sys::BufferSourceLike })
            }
            Pos::Ret | Pos::RetJs => self.buffer_enum(),
            Pos::Elem if mono => self.buffer_enum(),
            // Inside a type the two classes are any value, as a union
            // with no common type is.
            _ => {
                self.warn(
                    "union `ArrayBuffer | ArrayBufferView` has no common supertype, \
                     erased to JsValue",
                );
                Ok(handle(quote! { JsValue }, pos))
            }
        }
    }

    /// The arms of an argument of the type `t`, a `buffer`: `None` for
    /// any other type.
    pub(crate) fn buffer_arms(
        &self,
        t: &Type,
        cx: &Context<'_>,
        at: &At<'_>,
    ) -> Option<Result<Vec<Arm>, Unbound>> {
        if !self.is_buffer(t, cx) {
            return None;
        }
        let arm = |ty: Type, word: &str| -> Result<Arm, Unbound> {
            let given = Given::Param(self.ty(&ty, cx, at, Pos::Arg)?);
            let word = word.to_string();
            Ok(Arm {
                ty,
                word,
                given,
                literal: false,
                held: false,
            })
        };
        if self.options.experimental_generic_mono {
            return Some(arm(Type::Buffer, "Buffer").map(|a| vec![a]));
        }
        let arms = [
            arm(global("ArrayBuffer"), "ArrayBuffer"),
            arm(global("ArrayBufferView"), "TypedArray"),
            arm(bytes(), "Slice"),
        ];
        Some(arms.into_iter().collect())
    }

    /// A typed array's copy, `T[]`, beside each typed array that is a
    /// parameter of `m` or an arm of its enum, after the parameter's other
    /// arms: Rust's slice of its element, `&[T]` as `slice = "copy"`
    /// (CONVENTIONS.md, "Typed-array unions"). The IR states none: the copy is
    /// the language's. A list of numbers beside it, or of its element, is
    /// the same copy. An enum that is an arm pairs its own typed arrays
    /// where it holds such a list (`Float32Array | number[]`), and is
    /// otherwise passed whole as an alias of classes alone is. A list an
    /// overload of `set` takes
    /// at that position as `arr<T>` (a `{@slice array}` hint) stands for
    /// the copy, as does a view one is lent there (`*T[]`, `*mut T[]`),
    /// and `f16` has no slice. `passed` pairs each position
    /// that passes a parameter as itself with the parameter's index: one a
    /// `@js(args)` template computes from it has no copy.
    pub(crate) fn copies(
        &self,
        m: &Member,
        set: &[&Member],
        positions: &mut [Position],
        passed: &[(usize, usize)],
        cx: &Context<'_>,
        at: &At<'_>,
    ) -> Result<(), Unbound> {
        for &(i, j) in passed {
            let (Some((_, arms, _)), Some(p)) = (positions.get_mut(i), m.params.get(j)) else {
                continue;
            };
            let listed = |s: Scalar| {
                let list = Type::Array(Box::new(Type::Scalar(s)));
                set.iter().any(|o| {
                    o.params.len() == m.params.len()
                        && (o.params.get(j))
                            .is_some_and(|p| self.symbols.empties(&p.ty, cx).0 == list)
                })
            };
            // A view the overload that differs in it alone is lent there is
            // the slice of it.
            let lent = |s: Scalar| {
                let elem = Type::Scalar(s);
                let same = |(i, (o, own)): (usize, (&Param, &Param))| match i == j {
                    true => {
                        matches!(self.symbols.empties(&o.ty, cx).0, Type::View { elem: e, .. } if *e == elem)
                    }
                    false => o.name == own.name && o.ty == own.ty,
                };
                set.iter().any(|o| {
                    o.params.len() == m.params.len()
                        && o.params.iter().zip(&m.params).enumerate().all(same)
                })
            };
            // A list of numbers, or of the element of a typed array beside it.
            let numbers = |t: &Type, beside: &[Type]| match self.symbols.empties(t, cx).0 {
                Type::Array(e) => match *e {
                    Type::Scalar(Scalar::F64) | Type::BigInt => true,
                    Type::Scalar(s) => {
                        (beside.iter()).any(|b| self.typed_array_element(b, cx) == Some(s))
                    }
                    _ => false,
                },
                _ => false,
            };
            let arms_of = |t: &Type| match self.arm_union(t, cx) {
                Some(u) => match self.symbols.empties(&u, cx).0 {
                    Type::Union(arms) => Some(arms),
                    t => Some(vec![t]),
                },
                None => None,
            };
            let mut paired = Vec::new();
            for t in arms_of(&p.ty).unwrap_or_else(|| vec![self.symbols.empties(&p.ty, cx).0]) {
                match arms_of(&t).filter(|_| self.valued(&t, cx)) {
                    Some(nested) if nested.iter().any(|t| numbers(t, &nested)) => {
                        paired.extend(nested)
                    }
                    Some(_) => {}
                    None => paired.push(t),
                }
            }
            let (mut copies, mut viewed) = (Vec::new(), false);
            for t in &paired {
                let Some(s) = self.typed_array_element(t, cx) else {
                    continue;
                };
                let copy = Type::Vec(Box::new(Type::Scalar(s)));
                let had =
                    arms.iter().any(|a| a.ty == copy) || copies.iter().any(|c: &Arm| c.ty == copy);
                if s == Scalar::F16 || listed(s) || had {
                    continue;
                }
                if lent(s) {
                    viewed = true;
                    continue;
                }
                let given = Given::Param(self.ty(&copy, cx, at, Pos::Arg)?);
                copies.push(Arm {
                    ty: copy,
                    word: "Slice".to_string(),
                    given,
                    literal: false,
                    held: false,
                });
            }
            // A list of numbers beside a typed array is passed as its copy,
            // or as the view.
            if !copies.is_empty() || viewed {
                arms.retain(|a| !numbers(&a.ty, &paired));
            }
            arms.extend(copies);
        }
        Ok(())
    }

    /// The element of `t`, under its empties, where it is a typed array
    /// class of the standard library.
    fn typed_array_element(&self, t: &Type, cx: &Context<'_>) -> Option<Scalar> {
        let (core, ..) = self.symbols.empties(t, cx);
        let Type::Named(r) = core else {
            return None;
        };
        let [name] = r.path.segments.as_slice() else {
            return None;
        };
        if !r.args.is_empty() || self.symbols.lib_of(&r.path, cx).is_none() {
            return None;
        }
        Scalar::ALL
            .into_iter()
            .find(|s| s.typed_array() == Some(name.as_str()))
    }

    /// A view the IR states beside a `buffer` overload is that buffer's
    /// bytes, so they stay the one slice. Under mono the buffer's arm
    /// takes a shared view itself, and the view's overload is the same
    /// binding, as absent as the buffer can be; without it the buffer has
    /// no copy of its own, unless a sibling takes the copy or the
    /// `Uint8Array` it is derived from. `positions` are those of `m`'s
    /// parameters, among the overloads `set`, each taken `whole` or not.
    pub(crate) fn fold_views(
        &self,
        m: &Member,
        set: &[&Member],
        positions: &mut [Position],
        whole: bool,
        cx: &Context<'_>,
        at: &At<'_>,
    ) -> Result<(), Unbound> {
        let mono = self.options.experimental_generic_mono;
        let core = |t: &Type| self.symbols.empties(t, cx).0;
        // The overload that differs from `m` in taking `is` at `j`.
        let beside = |j: usize, is: &dyn Fn(&Type) -> bool| {
            set.iter().copied().find(|b| {
                let same = |(i, (b, own)): (usize, (&Param, &Param))| {
                    b.name == own.name
                        && match i == j {
                            true => is(&core(&b.ty)),
                            false => b.ty == own.ty,
                        }
                };
                b.params.len() == m.params.len()
                    && b.params.iter().zip(&m.params).enumerate().all(same)
            })
        };
        let buffer = |t: &Type| *t == Type::Buffer;
        // A copy the IR states, or the one a `Uint8Array` derives.
        let uint8 = |t: &Type| self.typed_array_element(t, cx) == Some(Scalar::U8);
        let copy = |t: &Type| match t {
            Type::Vec(_) => true,
            Type::Union(arms) => arms.iter().any(uint8),
            t => uint8(t),
        };
        for (j, p) in m.params.iter().enumerate().take(positions.len()) {
            // A list of numbers beside a typed array is passed as the
            // typed array's copy, or the list of its element a hint asks
            // for, an overload beside the enum of the two.
            let numbers = |t: &Type| matches!(t, Type::Array(e) if matches!(**e, Type::Scalar(Scalar::F64) | Type::BigInt));
            let typed_copy = |t: &Type| match t {
                Type::Vec(e) => matches!(**e, Type::Scalar(_)),
                Type::Array(e) => matches!(**e, Type::Scalar(s) if s != Scalar::F64),
                _ => false,
            };
            let arms = &mut positions[j].1;
            if arms.len() > 1 && !typed_copy(&core(&p.ty)) && beside(j, &typed_copy).is_some() {
                arms.retain(|a| !numbers(&a.ty));
            }
            let view = |t: &Type| matches!(t, Type::View { .. });
            // A view of the buffer's bytes stands for them: one of any
            // other element is a binding beside them.
            let of_bytes = |t: &Type| matches!(t, Type::View { elem, .. } if **elem == Type::Scalar(Scalar::U8));
            let shared = |t: &Type| of_bytes(t) && matches!(t, Type::View { mutable: false, .. });
            // The view, and the buffer's parameter it is lent beside.
            let viewed = match core(&p.ty) {
                Type::Buffer => {
                    let lent = beside(j, &of_bytes).or_else(|| beside(j, &view));
                    lent.map(|v| (core(&v.params[j].ty), p))
                }
                t @ Type::View { .. } => beside(j, &buffer).map(|b| (t, &b.params[j])),
                _ => None,
            };
            let Some((viewed, lent)) = viewed else {
                continue;
            };
            if mono && shared(&viewed) {
                // The buffer's arms as they are, so its `Option` and its
                // `null` stay: only what takes the bytes takes the view.
                let ty = Type::View {
                    elem: Box::new(Type::Buffer),
                    mutable: false,
                };
                let mut arms = self.arms(lent, whole, cx, at)?;
                for a in &mut arms {
                    if let Given::Param(_) = a.given {
                        a.ty = a.ty.map(&|t| (*t == Type::Buffer).then(|| ty.clone()));
                    }
                }
                positions[j].1 = arms;
            } else if !mono
                && buffer(&core(&p.ty))
                && of_bytes(&viewed)
                && beside(j, &copy).is_none()
            {
                positions[j].1.retain(|a| a.ty != bytes());
            }
        }
        Ok(())
    }

    /// How a callable's own result of the type `t` is read where it is a
    /// `buffer`, with the bytes it reads as.
    pub(crate) fn bytes(
        &self,
        t: &Type,
        cx: &Context<'_>,
    ) -> Result<Option<(TokenStream, Bytes)>, Unbound> {
        let (core, undefined, null) = self.symbols.empties(t, cx);
        if self.symbols.head(&core, cx) != Type::Buffer || undefined && null {
            return Ok(None);
        }
        self.reads_bytes.set(true);
        let handle = self.buffer_enum()?;
        let read = quote! { __ts_gen_buffer_bytes(&v) };
        Ok(Some(match undefined || null {
            true => (
                quote! { Option<Vec<u8>> },
                Bytes {
                    import: quote! { Option<JsValue> },
                    handle: quote! { Option<#handle> },
                    read: quote! { v.map(|v| #read) },
                },
            ),
            false => (
                quote! { Vec<u8> },
                Bytes {
                    import: quote! { JsValue },
                    handle,
                    read,
                },
            ),
        }))
    }

    /// The bytes of a `buffer` handle, where a binding reads one: a view
    /// contributes its own window of its `ArrayBuffer`, whatever its
    /// element, and an `ArrayBuffer` all of it.
    pub(crate) fn bytes_helper(&self) -> TokenStream {
        if !self.reads_bytes.get() {
            return quote! {};
        }
        quote! {
            #[wasm_bindgen]
            extern "C" {
                #[wasm_bindgen(js_name = "Uint8Array")]
                type __TsGenBytes;
                #[wasm_bindgen(constructor, js_class = "Uint8Array")]
                fn new(__ts_gen_buffer: &JsValue, __ts_gen_offset: f64, __ts_gen_length: f64) -> __TsGenBytes;
                #[wasm_bindgen(method, getter, js_class = "Uint8Array")]
                fn buffer(this: &__TsGenBytes) -> JsValue;
                #[wasm_bindgen(method, getter, js_class = "Uint8Array", js_name = "byteOffset")]
                fn byte_offset(this: &__TsGenBytes) -> f64;
                #[wasm_bindgen(method, getter, js_class = "Uint8Array", js_name = "byteLength")]
                fn byte_length(this: &__TsGenBytes) -> f64;
                #[wasm_bindgen(js_namespace = ArrayBuffer, js_name = "isView")]
                fn __ts_gen_is_view(__ts_gen_value: &JsValue) -> bool;
            }
            fn __ts_gen_buffer_bytes(__ts_gen_value: &JsValue) -> Vec<u8> {
                let __ts_gen_view: &__TsGenBytes = ::wasm_bindgen::JsCast::unchecked_ref(__ts_gen_value);
                let __ts_gen_bytes = match __ts_gen_is_view(__ts_gen_value) {
                    true => __TsGenBytes::new(
                        &__ts_gen_view.buffer(),
                        __ts_gen_view.byte_offset(),
                        __ts_gen_view.byte_length(),
                    ),
                    false => __TsGenBytes::new(__ts_gen_value, 0.0, __ts_gen_view.byte_length()),
                };
                ::wasm_bindgen::JsCast::unchecked_into::<::js_sys::Uint8Array>(__ts_gen_bytes).to_vec()
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::{rust, GenerateOptions};

    fn mono() -> GenerateOptions {
        GenerateOptions::new().experimental_generic_mono(true)
    }

    #[track_caller]
    fn has(out: &str, item: &str) {
        let flat = |s: &str| s.split_whitespace().collect::<Vec<_>>().join(" ");
        assert!(flat(out).contains(&flat(item)), "no `{item}` in:\n{out}");
    }

    #[test]
    fn a_typed_array_is_also_its_copy() {
        let ir = "ir 1;\nenum Payload { Str(str); Bytes(Uint8Array); }\n\
                  enum List { Floats(Float32Array); Numbers(arr<f64>); }\n\
                  enum Label { List(List); Str(str); }\n\
                  enum Floats { F32(Float32Array); F64(Float64Array); }\n\
                  enum Vector { Floats(Floats); Numbers(arr<f64>); }\n\
                  interface Message { get payload(): Payload; set payload(value: Payload); }\n\
                  encode(buffer: Uint8Array);\nuniform(data: List);\nlabel(value: Label);\nquery(vector: Vector);\n\
                  entries(values: BigInt64Array);\nentries(values: arr<i64>);\n\
                  enum Narrow { Floats(Float32Array); Numbers(arr<f32>); }\nshade(color: Narrow);";
        for options in [GenerateOptions::new(), mono()] {
            let out = rust(ir, &options);
            // A list of the typed array's own element is the copy too.
            has(
                &out,
                r#"pub fn shade_with_slice(#[wasm_bindgen(slice = "copy")] color: &[f32]);"#,
            );
            assert!(!out.contains("slice = \"array\")] color"), "{out}");
            // After the arms, the IR stating none.
            has(&out, "pub fn encode(buffer: &Uint8Array);");
            has(
                &out,
                r#"pub fn encode_with_slice(#[wasm_bindgen(slice = "copy")] buffer: &[u8]);"#,
            );
            has(
                &out,
                r#"pub fn set_payload_with_slice(this: &Message, #[wasm_bindgen(slice = "copy")] val: &[u8]);"#,
            );
            // A list of numbers beside one is the copy, in an enum that is
            // an arm too.
            has(
                &out,
                r#"pub fn uniform_with_slice(#[wasm_bindgen(slice = "copy")] data: &[f32]);"#,
            );
            has(
                &out,
                r#"pub fn label_with_slice(#[wasm_bindgen(slice = "copy")] value: &[f32]);"#,
            );
            // Typed arrays alone in an enum that is an arm are passed whole.
            has(
                &out,
                r#"pub fn query_with_slice(#[wasm_bindgen(slice = "array")] vector: &[f64]);"#,
            );
            // A list the overloads take as `arr<T>` stands for the copy.
            has(
                &out,
                r#"pub fn entries_with_slice(#[wasm_bindgen(slice = "array")] values: &[i64]);"#,
            );
            assert!(!out.contains("slice = \"copy\")] values"), "{out}");
            assert!(!out.contains("slice = \"copy\")] vector"), "{out}");
        }
    }

    #[test]
    fn a_setter_of_a_view_takes_any_typed_array() {
        let ir = "ir 1;\ninterface Frame { get data(): ArrayBufferView; set data(value: ArrayBufferView); }";
        let out = rust(ir, &GenerateOptions::new());
        has(
            &out,
            "pub fn set_data<T: ::js_sys::TypedArray>(this: &Frame, val: &T);",
        );
        let out = rust(ir, &mono());
        has(&out, "pub fn set_data<T: ::js_sys::TypedArray>(this: &Frame, val: &T) where T: ::wasm_bindgen::convert::RefIntoWasmAbi;");
    }

    #[test]
    fn a_typed_array_is_the_first_letter_that_names_nothing() {
        let ir = "ir 1;\ninterface U {}\ninterface Frame<T> { get data(): ArrayBufferView; set data(value: ArrayBufferView); }";
        let out = rust(ir, &GenerateOptions::new());
        has(
            &out,
            "V: ::js_sys::TypedArray>( this: &Frame<T>, val: &V, );",
        );
    }

    #[test]
    fn a_dictionary_passes_a_typed_array_on_to_its_setter() {
        let ir = "ir 1;\ninterface Frame { @js(object = { data = data }) new(data: ArrayBufferView); get data(): ArrayBufferView; set data(value: ArrayBufferView); get more(): ArrayBufferView?; set more(value: ArrayBufferView); }";
        let out = rust(ir, &GenerateOptions::new());
        has(
            &out,
            "pub fn new<T: ::js_sys::TypedArray>(data: &T) -> Frame {",
        );
        has(
            &out,
            "pub fn builder<T: ::js_sys::TypedArray>(data: &T) -> FrameBuilder {",
        );
        has(
            &out,
            "pub fn more<T: ::js_sys::TypedArray>(self, val: &T) -> Self { self.inner.set_more(val); self }",
        );
        let out = rust(ir, &mono());
        has(&out, "pub fn builder<T: ::js_sys::TypedArray>(data: &T) -> FrameBuilder where T: ::wasm_bindgen::convert::RefIntoWasmAbi, {");
    }

    #[test]
    fn a_buffer_argument_is_each_class_and_the_bytes() {
        let out = rust(
            "ir 1;\nenum Value { Text(str); Bytes(buffer); }\nput(key: str, value: Value);",
            &GenerateOptions::new(),
        );
        has(&out, "pub fn put(key: &str, value: &str);");
        has(
            &out,
            "pub fn put_with_array_buffer(key: &str, value: &ArrayBuffer);",
        );
        has(
            &out,
            "pub fn put_with_typed_array(key: &str, value: &Object);",
        );
        has(
            &out,
            "pub fn put_with_slice(key: &str, #[wasm_bindgen(slice = \"copy\")] value: &[u8]);",
        );
    }

    #[test]
    fn a_buffer_argument_is_one_under_mono() {
        let ir = "ir 1;\nenum Value { Text(str); Bytes(buffer); }\nput(key: str, value: Value);\njoin(parts: arr<buffer>);";
        let out = rust(ir, &mono());
        has(&out, "pub fn put_with_buffer( key: impl ::wasm_bindgen::JsStringLike, #[wasm_bindgen(slice = \"copy\")] value: impl ::js_sys::BufferSourceLike, );");
        has(
            &out,
            "pub fn join(parts: &[impl ::js_sys::BufferSourceLike]);",
        );
        let out = rust(ir, &GenerateOptions::new());
        has(&out, "pub fn join(parts: &[JsValue]);");
    }

    #[test]
    fn an_optional_buffer_takes_the_option_on_its_first_arm() {
        let ir = "ir 1;\ndecode();\ndecode(input: buffer);\ndecode(input: buffer?, label: str);";
        let out = rust(ir, &GenerateOptions::new());
        has(
            &out,
            "pub fn decode_with_array_buffer_and_label(input: Option<&ArrayBuffer>, label: &str);",
        );
        has(
            &out,
            "pub fn decode_with_typed_array_and_label(input: &Object, label: &str);",
        );
        let out = rust(ir, &mono());
        has(&out, "input: Option<impl ::js_sys::BufferSourceLike>,");
    }

    #[test]
    fn a_view_beside_its_buffer_is_the_buffers_bytes() {
        let ir = "ir 1;\npeek(data: buffer);\npeek(data: *u8[]);\nfill(data: buffer);\nfill(data: *mut u8[]);";
        let out = rust(ir, &GenerateOptions::new());
        has(&out, "pub fn peek(data: &ArrayBuffer);");
        has(
            &out,
            "pub fn peek_with_slice(#[wasm_bindgen(slice = \"view\")] data: &[u8]);",
        );
        assert!(!out.contains("\"copy\""), "{out}");
        // `impl BufferSourceLike` takes the shared view itself, and not
        // one the callee writes.
        let out = rust(ir, &mono());
        has(
            &out,
            "pub fn peek(#[wasm_bindgen(slice = \"view\")] data: impl ::js_sys::BufferSourceLike);",
        );
        assert!(!out.contains("peek_with"), "{out}");
        has(
            &out,
            "pub fn fill(#[wasm_bindgen(slice = \"copy\")] data: impl ::js_sys::BufferSourceLike);",
        );
        has(
            &out,
            "pub fn fill_with_slice(#[wasm_bindgen(slice = \"view\")] data: &mut [u8]);",
        );
    }

    #[test]
    fn a_view_beside_a_buffer_that_can_be_absent_leaves_it_as_absent() {
        let ir = "ir 1;\nload(data: buffer!, usage: u32);\nload(data: *u8[], usage: u32);\n\
                  read(into: ArrayBufferView!, at: f64);\nread(into: *mut u8[], at: f64);";
        let out = rust(ir, &GenerateOptions::new());
        has(&out, "pub fn load(data: &ArrayBuffer, usage: u32);");
        has(
            &out,
            "pub fn load_with_typed_array(data: &Object, usage: u32);",
        );
        has(&out, "pub fn load_with_null(usage: u32)");
        has(
            &out,
            "pub fn load_with_slice(#[wasm_bindgen(slice = \"view\")] data: &[u8], usage: u32);",
        );
        // An `ArrayBufferView` has no copy: its bytes are the view alone.
        has(&out, "pub fn read(into: &Object, at: f64);");
        has(&out, "pub fn read_with_null(at: f64)");
        has(
            &out,
            "pub fn read_with_slice(#[wasm_bindgen(slice = \"view\")] into: &mut [u8], at: f64);",
        );
        assert!(!out.contains("\"copy\""), "{out}");
        let out = rust(ir, &mono());
        has(&out, "pub fn load(#[wasm_bindgen(slice = \"view\")] data: impl ::js_sys::BufferSourceLike, usage: u32);");
        has(&out, "pub fn load_with_null(usage: u32)");
        assert!(!out.contains("load_with_slice"), "{out}");
        // One that can be omitted is the `Option` it was.
        let ir = "ir 1;\ndecode(input: buffer?, label: str);\ndecode(input: *u8[], label: str);";
        let out = rust(ir, &mono());
        has(&out, "pub fn decode( #[wasm_bindgen(slice = \"view\")] input: Option<impl ::js_sys::BufferSourceLike>, label: impl ::wasm_bindgen::JsStringLike, );");
        assert!(!out.contains("decode_with"), "{out}");
    }

    #[test]
    fn a_view_of_other_elements_beside_a_buffer_is_a_binding_of_its_own() {
        let ir = "ir 1;\nload(data: buffer!, usage: u32);\nload(data: *u8[], usage: u32);\n\
                  load(data: *f32[], usage: u32);\nread(data: buffer);\nread(data: *u16[]);";
        let out = rust(ir, &GenerateOptions::new());
        has(
            &out,
            "pub fn load_with_u8_slice(#[wasm_bindgen(slice = \"view\")] data: &[u8], usage: u32);",
        );
        has(
            &out,
            "pub fn load_with_f32_slice(#[wasm_bindgen(slice = \"view\")] data: &[f32], usage: u32);",
        );
        // Beside a view of another element alone, the bytes are the copy
        // they were.
        has(
            &out,
            "pub fn read_with_slice(#[wasm_bindgen(slice = \"copy\")] data: &[u8]);",
        );
        has(
            &out,
            "pub fn read_with_u16_slice(#[wasm_bindgen(slice = \"view\")] data: &[u16]);",
        );
        // Only its bytes are an `impl BufferSourceLike`'s to take.
        let out = rust(ir, &mono());
        has(&out, "pub fn load(#[wasm_bindgen(slice = \"view\")] data: impl ::js_sys::BufferSourceLike, usage: u32);");
        has(
            &out,
            "pub fn load_with_f32_slice(#[wasm_bindgen(slice = \"view\")] data: &[f32], usage: u32);",
        );
        has(
            &out,
            "pub fn read(#[wasm_bindgen(slice = \"copy\")] data: impl ::js_sys::BufferSourceLike);",
        );
        has(
            &out,
            "pub fn read_with_slice(#[wasm_bindgen(slice = \"view\")] data: &[u16]);",
        );
    }

    #[test]
    fn a_typed_array_lent_as_a_view_has_no_copy() {
        let ir = "ir 1;\nenum List { Floats(Float32Array); Numbers(arr<f64>); }\n\
                  fill(buf: Uint8Array);\nfill(buf: *mut u8[]);\n\
                  send(data: Float32Array?, at: f64);\nsend(@js(unshared) data: *f32[], at: f64);\n\
                  uniform(data: List);\nuniform(data: *f32[]);\nuniform(data: List, offset: f64);";
        for options in [GenerateOptions::new(), mono()] {
            let out = rust(ir, &options);
            has(&out, "pub fn fill(buf: &Uint8Array);");
            has(
                &out,
                r#"pub fn fill_with_slice(#[wasm_bindgen(slice = "view")] buf: &mut [u8]);"#,
            );
            has(
                &out,
                r#"pub fn send_with_slice(#[wasm_bindgen(slice = "view")] data: &[f32], at: f64);"#,
            );
            has(
                &out,
                r#"pub fn uniform_with_slice(#[wasm_bindgen(slice = "view")] data: &[f32]);"#,
            );
            // The view's own copy for a shared memory, and that of an
            // overload no view is stated for.
            has(
                &out,
                r#"pub fn send_with_slice(#[wasm_bindgen(slice = "copy")] data: &[f32], at: f64);"#,
            );
            has(
                &out,
                r#"pub fn uniform_with_slice_and_offset(#[wasm_bindgen(slice = "copy")] data: &[f32], offset: f64);"#,
            );
            assert_eq!(out.matches("\"copy\"").count(), 2, "{out}");
        }
    }

    #[test]
    fn a_view_beside_the_buffers_copy_is_named_by_its_parameter() {
        let ir = "ir 1;\npeek(data: buffer);\npeek(data: *u8[]);\npeek(data: u8[]);";
        let out = rust(ir, &GenerateOptions::new());
        has(
            &out,
            "pub fn peek_with_slice(#[wasm_bindgen(slice = \"copy\")] data: &[u8]);",
        );
        has(
            &out,
            "pub fn peek_with_data_slice(#[wasm_bindgen(slice = \"view\")] data: &[u8]);",
        );
    }

    #[test]
    fn a_parameter_a_template_passes_through_keeps_its_copy() {
        let ir = "ir 1;\ninterface Opts {\n  @js(object)\n  new();\n  get signal(): AbortSignal?;\n  set signal(value: AbortSignal);\n}\n\
                  @js(args = (data, opts? { signal = ctl.signal }), let opts = Opts.new(), let ctl = AbortController.new(), cancel = ctl.abort)\n\
                  send(data: Uint8Array): future<unit>;\n\
                  @js(args = (\"fixed\"))\n\
                  label(): unit;";
        let out = rust(ir, &GenerateOptions::new());
        has(&out, "fn send(data: &Uint8Array)");
        has(
            &out,
            "fn send_with_slice(\n        #[wasm_bindgen(slice = \"copy\")] data: &[u8],\n    )",
        );
        assert!(!out.contains("fn label_with"), "{out}");
    }

    #[test]
    fn a_view_beside_a_uint8_array_s_copy_is_named_by_its_parameter() {
        let ir = "ir 1;\npeek(data: buffer);\npeek(data: *u8[]);\npeek(data: Uint8Array);";
        let out = rust(ir, &GenerateOptions::new());
        has(
            &out,
            "pub fn peek_with_slice(#[wasm_bindgen(slice = \"copy\")] data: &[u8]);",
        );
        has(
            &out,
            "pub fn peek_with_data_slice(#[wasm_bindgen(slice = \"view\")] data: &[u8]);",
        );
    }

    #[test]
    fn a_buffer_result_is_read_as_its_bytes_beside_the_handle() {
        let ir = "ir 1;\nclass Kv { read(key: str): buffer? throws; peek(key: str): buffer?; get all(): buffer; }";
        let out = rust(ir, &GenerateOptions::new());
        has(
            &out,
            "pub enum Buffer { ArrayBuffer(ArrayBuffer), Uint8Array(Uint8Array), }",
        );
        has(&out, "#[wasm_bindgen(method, catch, js_name = \"read\")] pub fn read_js_buffer(this: &Kv, key: &str) -> Result<Option<Buffer>, JsValue>;");
        has(&out, "#[wasm_bindgen(method, catch, js_name = \"read\")] fn __read(this: &Kv, key: &str) -> Result<Option<JsValue>, JsValue>;");
        has(&out, "pub fn read(&self, key: &str) -> Result<Option<Vec<u8>>, JsValue> { self.__read(key) .map(|v| v.map(|v| __ts_gen_buffer_bytes(&v))) }");
        has(&out, "pub fn peek(&self, key: &str) -> Option<Vec<u8>> { let v = self.__peek(key); v.map(|v| __ts_gen_buffer_bytes(&v)) }");
        has(
            &out,
            "#[wasm_bindgen(method, getter, js_name = \"all\")] fn __all(this: &Kv) -> JsValue;",
        );
        has(
            &out,
            "pub fn all(&self) -> Vec<u8> { let v = self.__all(); __ts_gen_buffer_bytes(&v) }",
        );
        has(
            &out,
            "fn __ts_gen_buffer_bytes(__ts_gen_value: &JsValue) -> Vec<u8> {",
        );
    }

    #[test]
    fn a_static_setter_widens_its_typed_array_as_an_instance_one_does() {
        let out = rust(
            "ir 1;\nclass Frame { static set data(value: ArrayBufferView); }",
            &GenerateOptions::new(),
        );
        assert!(
            out.contains("pub fn set_data<T: ::js_sys::TypedArray>(val: &T);"),
            "{out}"
        );
    }

    #[test]
    fn a_buffer_read_as_any_value_inside_a_type_is_warned_of_once() {
        let erased =
            "union `ArrayBuffer | ArrayBufferView` has no common supertype, erased to JsValue";
        let said = crate::warnings(
            "ir 1;\na(): arr<buffer>;\nb(p: future<buffer>);",
            &GenerateOptions::new(),
        );
        assert_eq!(said, erased);
        // Bytes, and the enum of its classes, lose nothing.
        let said = crate::warnings("ir 1;\na(p: buffer): buffer;", &GenerateOptions::new());
        assert_eq!(said, "");
        let said = crate::warnings("ir 1;\na(): arr<buffer>;", &mono());
        assert_eq!(said, "");
    }
}
