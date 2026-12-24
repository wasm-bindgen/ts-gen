//! Type aliases: the item each declares and the type a reference to one
//! reads as.
//!
//! An alias is a Rust alias of its type, which a reference reads through.
//! One that reaches itself is named where it is used.

use std::collections::HashSet;

use proc_macro2::TokenStream;
use quote::quote;
use ts_gen_abi::ir::{Alias, Bound, Decl, Type, TypeParam, TypeRef};
use ts_gen_abi::resolve::{Context, Location, Symbols, TypeDecl};

use crate::callables::names;
use crate::names::{cased, At};
use crate::naming::Kind;
use crate::types::{handle, Pos, Unbound};
use crate::Gen;

impl<'a> Gen<'a> {
    /// Whether the alias at `loc` reaches itself.
    fn recursive_alias(&self, loc: &Location) -> bool {
        if let Some(found) = self.recursive.borrow().get(loc) {
            return *found;
        }
        let found = self.symbols.recursive(loc);
        self.recursive.borrow_mut().insert(loc.clone(), found);
        found
    }

    /// The item the alias `a` of `at` declares.
    pub(crate) fn alias_item(&self, a: &'a Alias, at: &At<'a>) -> Result<TokenStream, Unbound> {
        let loc = at.loc(&a.name);
        let id = self.type_ident(&loc);
        let reexport = self
            .reexported(&loc)
            .map(|name| quote! { pub use #id as #name; });
        let cx = at.cx().with_tparams(&a.tparams);
        let (_, undefined, null) = self.symbols.empties(&a.ty, &cx);
        let empties = undefined || null;
        let mono = self.options.experimental_generic_mono;
        // Under mono an alias without type parameters is read through,
        // so one admitting an empty is the carrier a read of it takes.
        // An enum, and the two classes of a `buffer`, are what a read
        // of the alias gives.
        let read = self.is_enum(&a.ty, &cx)
            || self.enum_union(&a.ty, &cx).is_some()
            || self.is_buffer(&a.ty, &cx);
        let pos = match (mono && a.tparams.is_empty() && empties, read) {
            (true, _) => Pos::Param,
            (false, true) => Pos::Ret,
            (false, false) => Pos::Inner,
        };
        let target = match self.crossed(&a.ty, &cx, at)? {
            // A struct by value is the Rust struct a read of it gives.
            Some(_) => self.direct(&a.ty, &cx, at, Pos::Ret)?,
            None => self.ty(&a.ty, &cx, at, pos)?,
        };
        if id == target.to_string() {
            return Ok(quote! {});
        }
        let at_default = if mono { Pos::Param } else { Pos::Inner };
        let generics = self.alias_params(&a.tparams, &target, &cx, at, at_default)?;
        let deprecated = self.deprecated(&a.meta);
        let doc = crate::callables::doc(&a.meta.doc);
        Ok(quote! {
            #doc
            #deprecated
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
        let kept = |p: &TypeParam| names(target, &p.name);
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
            let name = cased(Kind::Type, &p.name);
            let default = match &p.default {
                Some(d) if trailing && !dropped(d) => Some(self.ty(d, cx, at, pos)?),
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

    /// Whether `t`, written in `cx`, is a unit enum, through its aliases.
    pub(crate) fn is_enum(&self, t: &Type, cx: &Context<'_>) -> bool {
        let Type::Named(r) = t else { return false };
        match self.symbols.resolve_decl(&r.path, cx) {
            Some((loc, TypeDecl::Enum(e))) => {
                let lib = self.symbols.lib_of(&r.path, cx);
                self.carried(&loc, lib, e).is_some()
            }
            Some((loc, TypeDecl::Alias(_))) if self.symbols.lib_of(&r.path, cx).is_none() => {
                match self.symbols.unfold(r, cx) {
                    Some((_, next)) if !self.recursive_alias(&loc) => self.is_enum(&next, cx),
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
        if self.recursive_alias(loc) {
            let path = self.type_path(loc, TypeDecl::Alias(a), None, cx, at)?;
            let args = self.type_args(r, &a.tparams, cx, at, Pos::Param, None)?;
            return Ok(handle(quote! { #path #args }, pos));
        }
        let (_, t) = self.symbols.unfold(r, cx).ok_or("alias")?;
        self.ty(&t, cx, at, pos)
    }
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
            Decl::Enum(_) | Decl::Member(_) | Decl::Struct(_) => {}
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
    fn a_default_naming_an_enum_of_payloads_is_any_value_in_either_mode() {
        let ir = "ir 1;\ninterface S { get a(): f64; }\ninterface T { get b(): f64; }\ninterface Of<E> { get e(): E; }\nenum Either { S(S); N(f64); }\ntype Handler<E = Either> = fn(Of<E>);\ntype Maybe<E = Either?> = fn(Of<E>);";
        for options in [GenerateOptions::new(), mono()] {
            let out = rust(ir, &options);
            has(&out, "pub type Handler<E = JsValue> =");
            has(&out, "pub type Maybe<E = JsValue> =");
        }
    }

    #[test]
    fn an_alias_keeps_a_type_parameter_by_its_cased_name() {
        let ir = "ir 1;\nclass Foo { go(); }\ntype Handler<PARAMS> = fn(PARAMS);\ntype Pair<TKey, T_VALUE, unused> = (TKey, T_VALUE);\ntype Opt<t> = t?;\ntype Maybe<_T = Foo> = arr<_T>;\ntype Dl<foo> = (foo, f64);\ntype Both<foo> = (foo, Foo);\nuse(h: Handler<str>, p: Pair<str, f64, f64>, o: Opt<Foo>, m: Maybe, d: Dl<str>, b: Both<str>);";
        for options in [GenerateOptions::new(), mono()] {
            let out = rust(ir, &options);
            has(&out, "pub type Handler<Params> =");
            has(&out, "pub type Pair<TKey, TValue> =");
            has(&out, "pub type Opt<T> =");
            has(&out, "pub type Maybe<T = Foo> =");
            has(&out, "pub type Dl<Foo> =");
            // The class a parameter is cased as is named from its module.
            has(&out, "pub type Both<Foo> = ArrayTuple<(Foo, self::Foo)>;");
        }
    }

    /// The alias's parameters, as [`crate::generics::apart`] names them.
    #[test]
    fn a_parameter_cased_as_a_name_the_output_spells_is_named_apart_or_dropped() {
        let ir = "ir 1;\nclass Foo { go(); }\ntype List<array> = arr<Foo>;\ntype Later<PROMISE> = fn() -> future<Foo>;\ntype O<js_option> = Foo?;\ntype N<number> = (Foo, f64);\ntype Used<array> = arr<array>;\ntype Both<number, Number2> = (number, Number2, f64);\ntype Kept<option, T = Foo> = fn(option) -> T;\ntype A<Self> = arr<Self>;\ntype B<self> = arr<self>;\ntype Plain<T, Item> = (T, Item);\nuse(l: List<str>, t: Later<str>, o: O<str>, n: N<str>, u: Used<str>, b: Both<str, str>, k: Kept<str>, a: A<str>, s: B<str>, p: Plain<str, str>);";
        for options in [GenerateOptions::new(), mono()] {
            let out = rust(ir, &options);
            // One the type doesn't name is dropped.
            has(&out, "pub type List = Array<Foo>;");
            has(&out, "pub type Later = Function<fn() -> Promise<Foo>>;");
            has(&out, "pub type O = JsOption<Foo>;");
            has(&out, "pub type N = ArrayTuple<(Foo, Number)>;");
            // One it names is numbered past what the output spells bare.
            has(&out, "pub type Used<Array2> = Array<Array2>;");
            has(
                &out,
                "pub type Both<Number3, Number2> = ArrayTuple<(Number3, Number2, Number)>;",
            );
            has(
                &out,
                "pub type Kept<Option2, T = Foo> = Function<fn(Option2) -> T>;",
            );
            has(&out, "pub type A<Self2> = Array<Self2>;");
            has(&out, "pub type B<Self2> = Array<Self2>;");
            has(&out, "pub type Plain<T, Item> = ArrayTuple<(T, Item)>;");
        }
    }

    #[test]
    fn a_list_of_an_enum_of_payloads_holds_the_enum_in_either_mode() {
        let ir = "ir 1;\nenum Part { Bytes(buffer); Blob(Blob); Text(str); }\nclass Blob { static a(parts: arr<Part>); static b(parts: arr<Part>?, n: f64); static c(): arr<Part>; }";
        for options in [GenerateOptions::new(), mono()] {
            let out = rust(ir, &options);
            has(&out, "pub fn a(parts: &[Part]);");
            has(&out, "pub fn b(parts: Option<&[Part]>, n: f64);");
            has(&out, "pub fn c() -> Vec<Part>;");
        }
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
        check("ir 1;\nclass Event {}\nclass Message extends Event {}\ninterface Map { get message(): Message; get close(): Message; }\nclass Socket { last<K in keyof Map>(key: K): Map[K] = Message; on<K in keyof Map>(key: K, handler: fn(Map[K] = Message)); }", &GenerateOptions::new(), &["pub fn last(this: &Socket, key: &str) -> Message;", "pub fn on(this: &Socket, key: &str, handler: &Function<fn(Message) -> Undefined>);"]);
    }

    #[test]
    fn an_associated_type_reads_at_its_bound() {
        check("ir 1;\nenum Unit_ { @js(\"hour\") Hour; @js(\"minute\") Minute; }\nenum Plurals { @js(\"hours\") Hours; @js(\"minutes\") Minutes; }\ntype Hour = \"hour\";\ninterface Rounding<U in (Unit_, Hour)> { type Plural = match U { Unit_ => Plurals, Hour => \"hours\" }; get unit(): Plural; }", &GenerateOptions::new(), &["-> Plurals;"]);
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
    fn an_alias_of_an_enum_is_a_rust_alias_of_it() {
        check("ir 1;\nclass Day {}\nenum Mode { @js(\"fast\") Fast; @js(\"slow\") Slow; }\nenum DayLike { Day(Day); Text(str); }\ntype Same = Mode;\ntype Like = DayLike;\ntype One = \"only\";\nset(m: Same, d: Like, e: Like?): Like;", &GenerateOptions::new(), &["pub type Same = Mode;", "pub type Like = DayLike;", "pub type One = JsString;", "pub fn set(m: Mode, d: &DayLike, e: Option<&DayLike>) -> DayLike;", "pub fn set_with_day_and_day(m: Mode, d: &Day, e: Option<&Day>) -> DayLike;", "pub fn set_with_str_and_str(m: Mode, d: &str, e: &str) -> DayLike;"]);
    }

    #[test]
    fn an_enum_inside_a_type_is_the_primitive_it_carries() {
        let ir = "ir 1;\nenum E { @js(\"a\") A; @js(\"b\") B; }\nenum N: u32 { One = 1; }\nenum L { @js(\"x\") X; @js(\"y\") Y; }\nclass Holder<T> {}\nlist(a: arr<E>): arr<N>;\nheld(): Holder<L>;\ncall(f: fn(E) -> N);\nmaybe(l: L?): E?;";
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
    fn an_alias_is_a_rust_alias_of_the_parameters_its_type_names() {
        check("ir 1;\nclass Pair<A, B> {}\ntype Name = str;\ntype Skip<A, B, C> = Pair<A, C>;\ntype Chained<T, U = T> = Pair<U, U>;\ntype WithDefault<T, U = str> = Pair<T, U>;\ntype Maybe<T> = T?;\nskip(value: Skip<str, f64, bool>, n: Name): Maybe<Name>;", &GenerateOptions::new(), &[
                "#[allow(dead_code)]\npub type Name = JsString;",
                "pub type Skip<A, C> = Pair<A, C>;",
                "pub type Chained<U> = Pair<U, U>;",
                "pub type WithDefault<T, U = JsString> = Pair<T, U>;",
                "pub type Maybe<T> = JsOption<T>;",
                "pub fn skip(value: &Pair<JsString, Boolean>, n: &str) -> Option<String>;",
            ]);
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
    fn an_enum_of_one_arm_a_binding_names_is_declared() {
        let ir = "ir 1;\nenum Hour { @js(\"hour\") Hour; }\ntick(h: Hour): Hour;";
        for options in [GenerateOptions::new(), mono()] {
            let out = rust(ir, &options);
            has(&out, "pub enum Hour {\n    Hour = \"hour\",\n}");
        }
    }

    #[test]
    fn the_enum_of_one_literal_is_declared_only_where_an_argument_reads_as_it() {
        let ir = "ir 1;\nenum Unit_ { @js(\"hour\") Hour; @js(\"minute\") Minute; }\ninterface Q<U in (Unit_, Hour)> { get u(): U; }\nenum Hour { @js(\"hour\") Hour; }\nuse(q: Q<Hour>);";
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
    fn the_libs_iterator_result_is_the_one_type_js_sys_has_for_it() {
        let ir = "ir 1;\ntype A = IteratorResult;\nenum B { Result(IteratorResult); Number(f64); }\nclass C { next(): IteratorResult; i(x: IteratorResult); i(x: str); y(a: A): B; }";
        for options in [GenerateOptions::new(), mono()] {
            let out = rust(ir, &options);
            for item in [
                "pub fn next(this: &C) -> IteratorNext;",
                "pub fn i(this: &C, x: &IteratorNext);",
                "pub fn y(this: &C, a: &IteratorNext) -> B;",
                "pub type A = IteratorNext;",
                "IteratorNext(IteratorNext),",
            ] {
                has(&out, item);
            }
            assert!(!out.contains("enum IteratorResult"), "{out}");
            assert_eq!(crate::warnings(ir, &options), "");
        }
    }
}
