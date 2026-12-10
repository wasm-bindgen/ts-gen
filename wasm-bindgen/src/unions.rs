//! The arms of an enum: those a `union` parameter binds one by one, the
//! variants its Rust enum tells apart, and the type arms share.
//!
//! A read tells an enum's arms apart at runtime, so its Rust enum has a
//! variant for each arm a read can tell: a literal as a unit variant, any
//! other type as a tuple variant of its return lowering, shapes last and
//! several as the one `Object`.

use std::collections::{HashMap, HashSet};

use proc_macro2::{TokenStream, TokenTree};
use quote::quote;
use ts_gen_abi::ir::{ClassKind, Decl, Literal, Path, Scalar, Type, TypeRef};
use ts_gen_abi::naming as shared;
use ts_gen_abi::resolve::{Context, Location, TypeDecl};
use ts_gen_abi::text::print_type;

use crate::names::{ident, At};
use crate::naming::to_pascal_case;
use crate::overloads::{Arm, Given};
use crate::types::{Pos, Unbound};
use crate::Gen;

/// The enums the output declares for no declaration of the IR's: a
/// `buffer`'s two classes, where one is read, and each enum of a lib
/// that no crate declares, where one is named.
#[derive(Clone, Default)]
pub(crate) struct Table {
    /// The type names taken at the top level.
    taken: HashSet<String>,
    /// Its name and its item at the end of the output, once it is read.
    buffer: Option<(String, TokenStream)>,
    /// Each lib enum named, with its lib and its name at the top level.
    pub(crate) libs: Vec<(Location, usize, String)>,
}

/// One variant of an enum.
pub(crate) struct Variant {
    pub name: String,
    /// The arm: a literal, or the type its payload holds.
    pub ty: Type,
    pub payload: Option<TokenStream>,
}

/// The variants the arms of an enum make.
pub(crate) struct Arms {
    pub variants: Vec<Variant>,
    pub fallback: bool,
    /// The shapes that share its `Object` arm, as the IR spells each.
    pub merged: Vec<String>,
    /// The Rust type of each of those shapes.
    pub shapes: Vec<TokenStream>,
}

impl Table {
    /// `name`, numbered where it is taken.
    fn declare(&mut self, name: &str) -> String {
        let mut out = name.to_string();
        let mut n = 2;
        while !self.taken.insert(out.clone()) {
            out = format!("{name}{n}");
            n += 1;
        }
        out
    }
}

/// The global `name`, from any context.
fn global(name: &str) -> Type {
    Type::Named(TypeRef {
        path: Path::rooted([name]),
        args: Vec::new(),
    })
}

/// `t` under the empties it admits: `undefined`, `null` or both.
pub(crate) fn under_empties(mut t: Type, undefined: bool, null: bool) -> Type {
    for (admits, null) in [(undefined, false), (null, true)] {
        if admits {
            t = Type::Nullable(Box::new(t), null);
        }
    }
    t
}

/// `t` with each path as its names alone: what a warning spells,
/// however the type was reached.
fn by_name(t: &Type) -> Type {
    t.map_named(&|r| {
        let path = Path::new(r.path.segments.iter().cloned());
        let args = r.args.iter().map(by_name).collect();
        Some(Type::Named(TypeRef { path, args }))
    })
}

impl<'a> Gen<'a> {
    /// The arms of a `union` parameter of type `t`: one per arm of its
    /// enum, as [`Gen::enum_union`] gives them, and the one any other
    /// type is. A string literal is a constant the binding passes.
    pub(crate) fn union_arms(
        &self,
        t: &Type,
        cx: &Context<'_>,
        at: &At<'_>,
    ) -> Result<Vec<Arm>, Unbound> {
        let given = match t {
            Type::Union(arms) => arms.clone(),
            t => {
                let (bare, ..) = self.symbols.empties(t, cx);
                vec![self.symbols.absolute(&bare, cx, &HashMap::new())]
            }
        };
        let mut arms: Vec<Arm> = Vec::new();
        for ty in normal(given) {
            if let Some(buffer) = self.buffer_arms(&ty, cx, at) {
                arms.extend(buffer?);
                continue;
            }
            let arm = match &ty {
                Type::Lit(l @ Literal::Str(_)) => Arm {
                    ty: ty.clone(),
                    word: String::new(),
                    given: Given::Const(l.clone()),
                },
                _ => self.arm(&ty, self.ty(&ty, cx, at, Pos::Arg)?, cx),
            };
            arms.push(arm);
        }
        Ok(arms)
    }

    /// Whether `t` is a shape: an interface the output declares, which
    /// has no runtime class.
    pub(crate) fn is_shape(&self, t: &Type, cx: &Context<'_>) -> bool {
        let Type::Named(r) = t else { return false };
        let lib = self.symbols.lib_of(&r.path, cx).is_some();
        match self.symbols.resolve_decl(&r.path, cx) {
            Some((loc, TypeDecl::Class(c))) => {
                c.kind == ClassKind::Interface && !lib && !self.stands_for_external(c, &loc)
            }
            _ => false,
        }
    }

    /// The variants the arms `arms` of an enum make, each payload as
    /// `at` names it.
    pub(crate) fn declared_arms(&self, arms: &[Type], at: &At<'_>) -> Result<Arms, Unbound> {
        let cx = Context::default();
        let mut kept: Vec<(Type, Option<TokenStream>)> = Vec::new();
        let mut shapes: Vec<(Type, Option<TokenStream>)> = Vec::new();
        let mut payloads: Vec<String> = Vec::new();
        let mut catch_all = false;
        // A `buffer` is one of two classes.
        let classes = |a: &Type| match a {
            Type::Buffer => vec![global("ArrayBuffer"), global("ArrayBufferView")],
            a => vec![a.clone()],
        };
        for a in arms.iter().flat_map(classes) {
            if matches!(a, Type::Lit(_)) {
                kept.push((a, None));
                continue;
            }
            let payload = self.ty(&a, &cx, at, Pos::Ret)?;
            let text = payload.to_string();
            if self.is_unresolved(&payload) {
                catch_all = true;
            } else if payloads.contains(&text) {
                continue;
            } else if text == "Object" || text.starts_with("Object <") || self.is_shape(&a, &cx) {
                payloads.push(text);
                shapes.push((a, Some(payload)));
            } else {
                payloads.push(text);
                kept.push((a, Some(payload)));
            }
        }
        // Shapes can't be told apart, so several are the one `Object`.
        let merged = shapes.len() > 1;
        let spelled_shape = |(a, _): &(Type, Option<TokenStream>)| print_type(&by_name(a));
        let sharing: Vec<String> = match merged {
            true => shapes.iter().map(spelled_shape).collect(),
            false => Vec::new(),
        };
        let sharing_types: Vec<TokenStream> = match merged {
            true => shapes.iter().filter_map(|(_, p)| p.clone()).collect(),
            false => Vec::new(),
        };
        let shape = match merged {
            true => Some((global("Object"), Some(quote! { Object }))),
            false => shapes.pop(),
        };
        let fallback = shape.is_some() && !catch_all;
        kept.extend(shape);
        if catch_all {
            kept.push((Type::Any, Some(quote! { JsValue })));
        }
        Ok(Arms {
            variants: variants(kept, &|e| self.ty(e, &cx, at, Pos::Elem).ok()),
            fallback,
            merged: sharing,
            shapes: sharing_types,
        })
    }

    /// The item of the enum `arms` under the name `id`.
    pub(crate) fn enum_item(&self, id: &syn::Ident, arms: &Arms) -> TokenStream {
        let variants = arms.variants.iter().map(|v| {
            let name = ident(&v.name);
            match (&v.ty, &v.payload) {
                (_, Some(payload)) => quote! { #name(#payload) },
                (Type::Lit(Literal::Str(s)), _) => quote! { #name = #s },
                _ => quote! { #name },
            }
        });
        let mut attrs = vec![quote! { private }];
        attrs.extend(arms.fallback.then(|| quote! { fallback }));
        quote! {
            #[wasm_bindgen(#(#attrs),*)]
            #[derive(Clone, Debug)]
            pub enum #id {
                #(#variants),*
            }
        }
    }

    /// Says that the shapes of `arms`, the variants of the enum `name`,
    /// share its `Object` arm.
    pub(crate) fn warn_merged(&self, name: &str, arms: &Arms) {
        if !arms.merged.is_empty() {
            self.warn(format!(
                "`{}` in one enum can't be told apart at runtime; they share one `Object` arm of `{name}`",
                arms.merged.join("`, `"),
            ));
        }
    }

    /// Takes the name of each type the output declares among `items` and
    /// the containers inside them, which the enum of a `buffer` isn't
    /// named.
    pub(crate) fn take_names(&self, items: &'a [Decl], at: &At<'a>) {
        for d in items {
            match d {
                Decl::Class(_) | Decl::Enum(_) | Decl::Alias(_) => {
                    let loc = at.loc(d.name().unwrap_or_default());
                    if self.surface.ty(&loc).is_some() {
                        let name = self.type_ident(&loc).to_string();
                        self.unions.borrow_mut().taken.insert(name);
                    }
                }
                Decl::Namespace(n) => self.take_names(&n.items, &at.inside(&n.name)),
                Decl::Module(m) => {
                    let inner = At {
                        module: Some(&m.spec),
                        ns: Vec::new(),
                    };
                    self.take_names(&m.items, &inner)
                }
                Decl::Member(_) => {}
            }
        }
    }

    /// The enum of the two classes a `buffer` is, declared at the end of
    /// the output where one is first read, and named bare, which every
    /// module's glob import of its parent brings in.
    pub(crate) fn buffer_enum(&self) -> Result<TokenStream, Unbound> {
        if let Some((name, _)) = &self.unions.borrow().buffer {
            let id = ident(name);
            return Ok(quote! { #id });
        }
        let arms = self.declared_arms(&[Type::Buffer], &At::default())?;
        let mut table = self.unions.borrow_mut();
        let name = table.declare(&shared::arm_name(&Type::Buffer));
        let id = ident(&name);
        table.buffer = Some((name, self.enum_item(&id, &arms)));
        Ok(quote! { #id })
    }

    /// The name of the enum at `loc` of the lib `lib`, which no crate
    /// declares: the output declares it at the end, under its own name,
    /// and names it bare as [`Gen::buffer_enum`] is.
    pub(crate) fn lib_enum(&self, loc: &Location, lib: usize) -> TokenStream {
        let mut table = self.unions.borrow_mut();
        let named = |(at, of, _): &&(Location, usize, String)| at == loc && *of == lib;
        let name = match table.libs.iter().find(named) {
            Some((.., name)) => name.clone(),
            None => {
                let name = table.declare(loc.path.last().map_or("", String::as_str));
                table.libs.push((loc.clone(), lib, name.clone()));
                name
            }
        };
        let id = ident(&name);
        quote! { #id }
    }

    /// The enum declared at the end of the output.
    pub(crate) fn union_enums(&self) -> TokenStream {
        let table = self.unions.borrow();
        let item = table.buffer.as_ref().map(|(_, item)| item);
        quote! { #item }
    }
}

/// The variants of the arms `kept`, each named for its literal or its
/// payload, a name used twice numbered. `held` is the type of a list's
/// element.
fn variants(
    kept: Vec<(Type, Option<TokenStream>)>,
    held: &dyn Fn(&Type) -> Option<TokenStream>,
) -> Vec<Variant> {
    let mut used = HashSet::new();
    let mut out = Vec::new();
    for (ty, payload) in kept {
        let base = match (&ty, &payload) {
            (Type::Lit(Literal::Str(_)), _) => shared::arm_name(&ty),
            // A record is named as written, where it reads as the
            // `Object` of its values, and a list by the name of its
            // elements, whatever they read as.
            (Type::Named(r), Some(p))
                if r.path
                    .segments
                    .last()
                    .is_some_and(|n| n.ends_with("Record"))
                    && p.to_string().starts_with("Object") =>
            {
                shared::arm_name(&ty)
            }
            // A typed array is named for its class.
            (Type::Vec(e) | Type::View { elem: e, .. }, Some(p)) => match &**e {
                Type::Scalar(s) => s
                    .typed_array()
                    .map_or_else(|| payload_name(p), str::to_string),
                _ => payload_name(p),
            },
            (Type::Array(e) | Type::ArrBox(e), Some(p)) => match element_name(e, held) {
                Some(name) => format!("VecOf{name}"),
                None => payload_name(p),
            },
            (Type::Tuple(_) | Type::TupleBox(_), Some(_)) => "Tuple".to_string(),
            (_, Some(payload)) => payload_name(payload),
            _ => "JsValue".to_string(),
        };
        let mut name = base.clone();
        let mut n = 2;
        while !used.insert(name.clone()) {
            name = format!("{base}{n}");
            n += 1;
        }
        out.push(Variant { name, ty, payload });
    }
    out
}

/// `arms`, each type once: a number literal beside another kind of arm a
/// number, and a boolean literal a boolean.
fn normal(arms: Vec<Type>) -> Vec<Type> {
    let ints = arms.iter().all(|a| matches!(a, Type::Lit(Literal::Int(_))));
    let mut out: Vec<Type> = Vec::new();
    for a in arms {
        let a = match a {
            Type::Lit(Literal::Int(_)) if !ints => Type::Scalar(Scalar::F64),
            Type::Lit(Literal::Bool(_)) => Type::Scalar(Scalar::Bool),
            Type::StrBox => Type::Str,
            a => a,
        };
        if !out.contains(&a) {
            out.push(a);
        }
    }
    out
}

/// What names a list of `e` in its variant, where its type does: a
/// declaration, a tuple, a union or an element that can be empty, or a
/// list, which is named for what it holds: as `held` types it, where
/// that is none of these.
fn element_name(e: &Type, held: &dyn Fn(&Type) -> Option<TokenStream>) -> Option<String> {
    match e {
        Type::Array(e) | Type::ArrBox(e) => {
            let of = element_name(e, held).or_else(|| Some(payload_name(&held(e)?)))?;
            Some(format!("VecOf{of}"))
        }
        Type::Tuple(_) | Type::TupleBox(_) => Some("Tuple".into()),
        Type::Named(_) => Some(shared::arm_name(e)),
        Type::Str | Type::StrBox => Some("String".into()),
        // An element that is one of several is any value by name.
        Type::Union(_) | Type::Nullable(..) | Type::Buffer => Some("JsValue".into()),
        _ => None,
    }
}

/// The name of a tuple variant: its payload's Rust type, a list as
/// `VecOf` its element and a safe integer as `Safe` its integer.
fn payload_name(payload: &TokenStream) -> String {
    let mut head = String::new();
    let mut tokens = payload.clone().into_iter();
    for t in tokens.by_ref() {
        match t {
            TokenTree::Ident(id) => head = id.to_string(),
            TokenTree::Punct(p) if p.as_char() == '<' => break,
            _ => {}
        }
    }
    let rest: TokenStream = tokens.collect();
    match head.as_str() {
        "Vec" => format!("VecOf{}", payload_name(&rest)),
        // Two widths are two arms.
        "SafeInteger" => format!("Safe{}", payload_name(&rest)),
        _ if head.starts_with(char::is_lowercase) => {
            let (first, tail) = head.split_at(1);
            format!("{}{tail}", first.to_uppercase())
        }
        _ => to_pascal_case(&head),
    }
}

#[cfg(test)]
mod tests {
    use crate::{rust, warnings, GenerateOptions};

    fn has(out: &str, item: &str) {
        assert!(out.contains(item), "no `{item}` in:\n{out}");
    }

    fn check(ir: &str, options: &GenerateOptions, items: &[&str]) {
        let out = rust(ir, options);
        items.iter().for_each(|item| has(&out, item));
    }

    fn all(out: &str, items: &[&str]) {
        items.iter().for_each(|item| has(out, item));
    }

    fn mono() -> GenerateOptions {
        GenerateOptions::new()
            .experimental_generic_mono(true)
            .fallible(true)
    }

    #[test]
    fn an_enum_of_payloads_is_an_enum_of_their_rust_types_a_read_is() {
        let out = rust(
            "ir 1;\nclass Leaf {}\nenum Body { Text(str); Leaf(Leaf); }\nenum Size { @js(\"auto\") Auto; Number(f64); }\nclass A { get body(): Body; find(): Body!; get size(): Size; }",
            &GenerateOptions::new(),
        );
        all(&out, &["pub fn body(this: &A) -> Body;", "pub fn find(this: &A) -> Option<Body>;", "#[wasm_bindgen(private)]\n#[derive(Clone, Debug)]\npub enum Body {\n    String(String),\n    Leaf(Leaf),\n}", "pub enum Size {\n    Auto = \"auto\",\n    F64(f64),\n}"]);
        assert_eq!(out.matches("pub enum Body").count(), 1, "{out}");
    }

    #[test]
    fn an_argument_borrows_its_enum_which_converts_from_each_source_of_a_payload() {
        let ir = "ir 1;\nclass Day {}\nenum DayLike { Day(Day); Text(str); @js(\"none\") None; Number(f64); }\ninterface Cal { find(day: DayLike, other: DayLike?): DayLike; set day(value: DayLike); }";
        for options in [GenerateOptions::new(), mono()] {
            let out = rust(ir, &options);
            let sources = [
                "Day",
                "&Day",
                "&str",
                "::std::string::String",
                "&::std::string::String",
                "::js_sys::JsString",
                "&::js_sys::JsString",
                "f64",
            ];
            for source in sources {
                let conversion = format!("impl ::core::convert::From<{source}> for DayLike {{");
                has(&out, &conversion);
            }
            // A literal converts from nothing.
            let conversions = out.matches("impl ::core::convert::From<").count();
            assert_eq!(conversions, sources.len(), "{out}");
            has(&out, "day: &DayLike, other: Option<&DayLike>)");
            has(&out, "val: &DayLike)");
            assert!(!out.contains("Into<"), "{out}");
        }
    }

    #[test]
    fn arms_of_one_rust_payload_are_one_variant_with_one_conversion_from_a_source() {
        let out = rust(
            "ir 1;\nenum X { A(str); B(Str); C(arr<str>); D(arr<Str>); E(Any); }\nuse(x: X);",
            &GenerateOptions::new(),
        );
        has(&out, "pub enum X {\n    String(String),\n    VecOfString(Vec<String>),\n    JsValue(JsValue),\n}");
        for source in ["&str", "Vec<String>", "JsValue"] {
            let conversion = format!("impl ::core::convert::From<{source}> for X {{");
            assert_eq!(out.matches(&conversion).count(), 1, "{out}");
        }
    }

    #[test]
    fn a_union_parameter_is_a_binding_per_arm() {
        check("ir 1;\nclass Opts {}\nenum Value { Text(str); Number(f64); }\nshow();\nshow(value: union Value);\nshow(value: union Value, opts: Opts);", &GenerateOptions::new(), &[
                "pub fn show();",
                "pub fn show_with_str(value: &str);",
                "pub fn show_with_f64(value: f64);",
                "pub fn show_with_str_and_opts(value: &str, opts: &Opts);",
                "pub fn show_with_f64_and_opts(value: f64, opts: &Opts);",
            ]);
    }

    #[test]
    fn a_union_parameter_passes_a_literal_arm_and_borrows_an_enum_that_is_an_arm() {
        check(
            "ir 1;\nclass Leaf {}\nenum Inner { @js(\"a\") A; Number(f64); }\nenum Outer { Inner(Inner); Leaf(Leaf); }\nenum Deep { @js(\"z\") Z; Outer(Outer); }\nnest(p: union Outer, q: union Deep);\nread(): Deep;",
            &GenerateOptions::new(),
            &[
                "pub fn nest(p: &Inner, q: &Outer);",
                "pub fn nest_with_leaf(p: &Leaf, q: &Outer);",
                "pub fn nest_z(p: &Inner) {\n    __nest_z(p, \"z\")\n}",
                "pub fn nest_z_with_leaf(p: &Leaf) {\n    __nest_z_with_leaf(p, \"z\")\n}",
                "pub enum Outer {\n    A = \"a\",\n    F64(f64),\n    Leaf(Leaf),\n}",
                "pub enum Deep {\n    Z = \"z\",\n    A = \"a\",\n    F64(f64),\n    Leaf(Leaf),\n}",
            ],
        );
    }

    #[test]
    fn two_union_parameters_are_named_in_full() {
        check(
            "ir 1;\nclass A {}\nclass B {}\nenum AB { A(A); B(B); }\ncompare(one: union AB, two: union AB);",
            &GenerateOptions::new(),
            &[
                "pub fn compare(one: &A, two: &A);",
                "pub fn compare_with_b_and_a(one: &B, two: &A);",
                "pub fn compare_with_a_and_b(one: &A, two: &B);",
                "pub fn compare_with_b_and_b(one: &B, two: &B);",
            ],
        );
    }

    #[test]
    fn a_setter_of_a_union_is_a_setter_per_arm() {
        check("ir 1;\nenum Id { Text(str); Number(f64); }\ninterface S { set id(value: union Id); }", &GenerateOptions::new(), &["#[wasm_bindgen(method, setter)]\n    pub fn set_id(this: &S, val: &str);", "#[wasm_bindgen(method, setter, js_name = \"id\")]\n    pub fn set_id_with_f64(this: &S, val: f64);"]);
    }

    #[test]
    fn a_union_written_where_a_type_is_has_no_binding() {
        let ir = "ir 1;\nread(): f64 | str;\ntake(x: str | f64);\neach(x: union str | f64);\nlist(x: arr<str | f64>);";
        let out = rust(ir, &GenerateOptions::new());
        assert!(!out.contains("fn "), "{out}");
        let said = warnings(ir, &GenerateOptions::new());
        let skipped = ["read", "take", "each", "list"]
            .map(|f| format!("`{f}`: no binding for a union the IR declares no enum for; skipped"));
        assert_eq!(said, skipped.join("\n"));
    }

    #[test]
    fn a_list_of_lists_is_named_for_what_they_hold() {
        let ir = "ir 1;\nenum A { No(bool); L(arr<arr<f64>>); }\nenum B { No(bool); L(Arr<arr<arr<U8>>>); }\nenum C { No(bool); L(arr<arr<u53>>); }\nenum D { No(bool); L(arr<arr<Any>>); }\nenum E { No(f64); L(arr<arr<bool>>); }\nenum F { No(bool); L(arr<arr<fn()>>); }\ninterface K { get a(): A; get b(): B; get c(): C; get d(): D; get e(): E; get f(): F; }";
        for options in [GenerateOptions::new(), mono()] {
            check(
                ir,
                &options,
                &[
                    "VecOfVecOfF64(Vec<Array<Number>>),",
                    "VecOfVecOfVecOfU8(Vec<Array<Array<Number>>>),",
                    "VecOfVecOfSafeU64(Vec<Array<Number>>),",
                    "VecOfVecOfJsValue(Vec<Array>),",
                    "VecOfVecOfBool(Vec<Array<Boolean>>),",
                    "VecOfVecOfFunction(Vec<Array<Function<fn() -> Undefined>>>),",
                ],
            );
        }
    }

    #[test]
    fn a_list_of_elements_that_can_be_empty_is_named_for_the_empty() {
        let ir = "ir 1;\nenum A { N(f64); L(arr<f64!>); }\nenum B { N(f64); L(arr<f64?>); }\nenum D { N(f64); L(arr<arr<f64!>>); }\ninterface K { get a(): A; get b(): B; get d(): D; }";
        check(
            ir,
            &mono(),
            &[
                "VecOfJsValue(Vec<JsNullable<Number>>),",
                "VecOfJsValue(Vec<JsOption<Number>>),",
                "VecOfVecOfJsValue(Vec<Array<JsNullable<Number>>>),",
            ],
        );
    }

    #[test]
    fn a_tuple_arm_is_the_variant_tuple() {
        check(
            "ir 1;\nclass A {}\nenum First { Pair((f64, f64)); A(A); }\nenum Second { Pair((str, f64)); Text(str); }\nfirst(): First;\nsecond(): Second;",
            &GenerateOptions::new(),
            &[
                "Tuple(ArrayTuple<(Number, Number)>),",
                "Tuple(ArrayTuple<(JsString, Number)>),",
            ],
        );
    }

    #[test]
    fn a_typed_array_arm_is_named_for_its_class() {
        check(
            "ir 1;\nenum X { A(i16[]); B(arr<i16>); C(f64); }\nenum Y { A(u8[]); B(str); }\nenum Z { A(arr<i8[]>); B(bool); }\nx(): X;\ny(): Y;\nz(): Z;",
            &GenerateOptions::new(),
            &[
                "pub enum X {\n    Int16Array(Vec<i16>),\n    F64(f64),\n}",
                "Uint8Array(Vec<u8>),",
                "VecOfInt8Array(Vec<Int8Array>),",
            ],
        );
    }

    #[test]
    fn a_safe_integer_arm_is_named_for_its_integer() {
        check(
            "ir 1;\nenum A { I(i53); U(u53); B(bool); }\nenum B { L(arr<u53>); B(bool); }\na(): A;\nb(): B;",
            &GenerateOptions::new(),
            &[
                "SafeI64(::wasm_bindgen::SafeInteger<i64>),\n    SafeU64(::wasm_bindgen::SafeInteger<u64>),",
                "VecOfSafeU64(Vec<::wasm_bindgen::SafeInteger<u64>>),",
            ],
        );
    }

    #[test]
    fn shapes_go_last_and_several_share_an_object_arm() {
        check("ir 1;\nclass Ticket {}\ninterface Opts { get a(): f64; }\ninterface Init { get b(): f64; }\nenum One { Opts(Opts); Ticket(Ticket); }\nenum Two { Opts(Opts); Init(Init); Ticket(Ticket); }\nenum Both { Opts(Opts); Init(Init); }\npick(): One;\npickAny(): Two;\nboth(): Both;", &GenerateOptions::new(), &["#[wasm_bindgen(private, fallback)]\n#[derive(Clone, Debug)]\npub enum One {\n    Ticket(Ticket),\n    Opts(Opts),\n}", "pub enum Two {\n    Ticket(Ticket),\n    Object(Object),\n}", "pub enum Both {\n    Object(Object),\n}", "pub fn both() -> Both;", "impl ::core::convert::From<Opts> for Both {\n    fn from(value: Opts) -> Self {\n        Self::Object(::core::convert::Into::into(value))\n    }\n}", "impl ::core::convert::From<&Init> for Two {"]);
    }

    #[test]
    fn shapes_sharing_an_object_arm_are_warned_of_once_for_the_enum() {
        let ir = "ir 1;\nclass Ticket {}\ninterface Opts { get a(): f64; }\ninterface Init { get b(): f64; }\ninterface More { get c(): f64; }\nenum First { Opts(Opts); Init(Init); More(More); Ticket(Ticket); }\nenum Unread { Opts(Opts); Init(Init); Text(str); }\nfirst(): First;\nsecond(x: First): First;";
        let said = warnings(ir, &GenerateOptions::new());
        let lines = [
            "`Opts`, `Init`, `More` in one enum can't be told apart at runtime; they share one `Object` arm of `First`",
            "`Opts`, `Init` in one enum can't be told apart at runtime; they share one `Object` arm of `Unread`",
        ];
        assert_eq!(said, lines.join("\n"));
    }

    #[test]
    fn a_literal_variant_is_named_as_a_string_enum_s() {
        check(
            "ir 1;\nenum Unit { @js(\"text/plain\") TextPlain; @js(\"a.b\") AB; @js(\"\") Empty; @js(\"*\") Star; }\nenum Mixed { @js(\"text/plain\") TextPlain; @js(\"a.b\") AB; @js(\"\") Empty; @js(\"*\") Star; N(f64); }\nread(): Mixed;\nunit(): Unit;",
            &GenerateOptions::new(),
            &[
                "pub enum Unit {\n    TextPlain = \"text/plain\",\n    AB = \"a.b\",\n    Empty = \"\",\n    Star = \"*\",\n}",
                "pub enum Mixed {\n    TextPlain = \"text/plain\",\n    AB = \"a.b\",\n    Empty = \"\",\n    Star = \"*\",\n    F64(f64),\n}",
            ],
        );
    }

    #[test]
    fn an_arm_of_any_value_is_the_catch_all_after_the_others() {
        check(
            "ir 1;\nclass A {}\nenum Loose { Any(Any); A(A); Text(str); }\nread(): Loose;",
            &GenerateOptions::new(),
            &["#[wasm_bindgen(private)]\n#[derive(Clone, Debug)]\npub enum Loose {\n    A(A),\n    String(String),\n    JsValue(JsValue),\n}"],
        );
    }

    #[test]
    fn a_variable_of_an_enum_reads_as_it() {
        let ir = "ir 1;\nclass A {}\nenum Mode { @js(\"a\") A; @js(\"b\") B; }\nenum Pick { Text(str); A(A); }\nget mode(): Mode;\nget pick(): Pick?!;\nget picks(): arr<Pick>;";
        check(
            ir,
            &GenerateOptions::new(),
            &[
                "pub static mode: Mode;",
                "pub static pick: Option<Nullable<Pick>>;",
                "pub static picks: Vec<Pick>;",
            ],
        );
        check(ir, &mono(), &["pub static pick: Nullable<Option<Pick>>;"]);
        assert_eq!(warnings(ir, &GenerateOptions::new()), "");
    }

    #[test]
    fn a_variable_of_a_buffer_is_any_value() {
        let ir = "ir 1;\nget b(): buffer;\nget c(): buffer?;";
        let ir = ts_gen_abi::text::parse(ir).expect("the IR parses");
        let options = GenerateOptions::new();
        let (out, diagnostics) = crate::generate_from_ir(ir, None, |_| {}, &options).unwrap();
        all(
            &out,
            &["pub static b: JsValue;", "pub static c: Option<JsValue>;"],
        );
        // No variable reads its bytes, or names the enum of its classes.
        assert!(!out.contains("pub enum Buffer"), "{out}");
        assert!(!out.contains("__ts_gen_buffer_bytes"), "{out}");
        let erased =
            "union `ArrayBuffer | ArrayBufferView` has no common supertype, erased to JsValue";
        assert_eq!(diagnostics.warnings, [erased]);
    }

    #[test]
    fn a_buffer_arm_is_its_two_classes_beside_a_class_named_buffer() {
        let ir = "ir 1;\nclass Buffer { get n(): f64; }\nenum V { Bytes(buffer); Text(str); Node(Buffer); }\nenum L { Each(arr<buffer>); Text(str); }\ntype Bytes = buffer;\ninterface O { get v(): V; }\n\
                  other(): buffer;\ntake(p: union V);\nlists(): L;";
        let items = [
            "pub enum V {\n    ArrayBuffer(ArrayBuffer),\n    Uint8Array(Uint8Array),\n    String(String),\n    Buffer(Buffer),\n}",
            "pub fn v(this: &O) -> V;",
            "pub fn take_with_buffer(p: &Buffer);",
            // The enum of a buffer read alone is numbered beside the class.
            "pub fn other_js_buffer() -> Buffer2;",
            "pub enum Buffer2 {\n    ArrayBuffer(ArrayBuffer),\n    Uint8Array(Uint8Array),\n}",
            "pub type Bytes = Buffer2;",
        ];
        check(ir, &GenerateOptions::new(), &items);
        check(
            ir,
            &GenerateOptions::new(),
            &[
                "pub fn take_with_str(p: &str);",
                "VecOfJsValue(Vec<JsValue>),",
            ],
        );
        check(ir, &mono(), &items);
        check(ir, &mono(), &["VecOfJsValue(Vec<Buffer2>),"]);
    }
}
