//! Declared enums: the Rust enum of one whose arms are all units, and
//! the functions its statics are.
//!
//! wasm-bindgen has an enum of string values and one of 32-bit numbers,
//! so Rust declares an enum whose arms, its bases' among them, are all
//! literals or all numbers that fit. Any other is no Rust type: it reads
//! as the union of what its arms stand for, each its literal, its number
//! or its payload's type, wherever it is named.

use std::cell::Cell;
use std::collections::HashMap;

use proc_macro2::TokenStream;
use quote::quote;
use ts_gen_abi::enums::{self, EnumRef, Flat, FlatArm, Shape};
use ts_gen_abi::ir::{
    Alias, Bound, Class, Decl, Enum, Ir, JsEntries, Literal, Member, Module, Namespace, Param,
    Type, TypeParam, TypeRef,
};
use ts_gen_abi::resolve::{Context, Location, TypeDecl};

use crate::decls::{overloads, Mod};
use crate::names::{ident, js_namespace_attr, At};
use crate::types::{Pos, Unbound};
use crate::Gen;

/// How an enum Rust declares no type for is read as its arms.
#[derive(Clone, Copy, PartialEq)]
enum Reading {
    /// In a member: an arm of several payloads, or of none and no
    /// literal, or of a type Rust has none for, leaves any value.
    Bound,
    /// In a declaration: several payloads are a tuple, and an arm with
    /// nothing to stand for any value.
    Declared,
}

/// The enums read as their arms.
#[derive(Default)]
pub(crate) struct Readings {
    /// Those being read, which one of them holding another reads as any
    /// value.
    held: Vec<Location>,
    /// What each read from no other is, by its lib and by whether a
    /// member reads it.
    read: HashMap<(Location, Option<usize>, bool), Result<Type, Unread>>,
}

/// Why an enum has an arm no binding states: the reason its one type has
/// no binding, or none for an arm that isn't one type.
type Unread = Option<Unbound>;

/// Whether the numbers of `flat` are negative, where one is.
fn signed(flat: &Flat<'_>) -> bool {
    flat.arms.iter().any(|a| a.value < 0)
}

impl<'a> Gen<'a> {
    /// The arms of the enum `e`, declared at `loc` by the IR or by the
    /// lib `lib`, where Rust declares it.
    fn unit_enum(&self, loc: &Location, lib: Option<usize>, e: &'a Enum) -> Option<Flat<'_>> {
        let this = EnumRef {
            loc: Some(loc.clone()),
            lib,
            decl: e,
        };
        let flat = enums::flatten(&self.symbols, this).ok()?;
        let fits = |a: &FlatArm<'_>| match signed(&flat) {
            true => i32::try_from(a.value).is_ok(),
            false => u32::try_from(a.value).is_ok(),
        };
        match flat.shape {
            Shape::Unit => Some(flat),
            Shape::Carrier(_) if flat.arms.iter().all(fits) => Some(flat),
            Shape::Carrier(_) | Shape::Payload => None,
        }
    }

    /// Whether Rust declares the enum `e` of `loc`, and then whether it
    /// is one of numbers.
    pub(crate) fn numeric(&self, loc: &Location, lib: Option<usize>, e: &'a Enum) -> Option<bool> {
        let flat = self.unit_enum(loc, lib, e)?;
        Some(matches!(flat.shape, Shape::Carrier(_)))
    }

    /// The statics of the enum `e` of `at`, which are the functions of a
    /// module of its name, as a namespace's are.
    pub(crate) fn statics(&self, e: &'a Enum, at: &At<'a>, root: &mut Mod) {
        let Some(held) = self.surface.ty(&at.loc(&e.name)) else {
            return;
        };
        let statics = e.members.iter().filter(|m| held.keeps(m));
        for set in overloads(statics) {
            self.functions(&set, &at.inside(&e.name), root);
        }
    }

    /// The enum of `items` the namespace `name` merges with.
    pub(crate) fn merged(items: &'a [Decl], name: &str) -> Option<&'a Enum> {
        items.iter().find_map(|d| match d {
            Decl::Enum(e) if e.name == name => Some(e),
            _ => None,
        })
    }

    /// A numeric or string enum: each arm with a value a variant, its
    /// bases' first, and each arm that repeats another's a constant of
    /// that variant. Nothing for an enum Rust declares no type for.
    pub(crate) fn enumeration(&self, e: &'a Enum, at: &At<'_>) -> TokenStream {
        let loc = at.loc(&e.name);
        let Some(flat) = self.unit_enum(&loc, None, e) else {
            return TokenStream::new();
        };
        // The enum standing for one literal as a type argument reads as
        // the enum only under mono.
        let lone = e.arms.len() == 1 && self.literals.contains(&loc);
        if lone && !self.options.experimental_generic_mono {
            return TokenStream::new();
        }
        let id = self.type_ident(&loc);
        let numbers = matches!(flat.shape, Shape::Carrier(_));
        let signed = signed(&flat);
        // A string enum's arms are only their values, and state no doc.
        let doc = |doc: &Option<String>| match numbers {
            true => crate::callables::doc(doc),
            false => quote! {},
        };
        let mut attrs = vec![quote! { private }];
        if numbers {
            attrs.extend(js_namespace_attr(&self.js_namespace(at)));
        }
        let arms = flat.arms.iter().filter_map(|a| {
            let name = ident(&a.arm.name);
            let doc = doc(&a.arm.meta.doc);
            let value = match (numbers, signed) {
                (true, true) => proc_macro2::Literal::i32_suffixed(a.value as i32),
                (true, false) => proc_macro2::Literal::u32_suffixed(a.value as u32),
                // A unit `@fallback` has no value to be a variant of.
                (false, _) => proc_macro2::Literal::string(a.arm.meta.attrs.js.literal()?),
            };
            Some(quote! { #doc #name = #value })
        });
        let consts = flat.aliases.iter().map(|(alias, of)| {
            let (name, of) = (ident(&alias.name), ident(&flat.arms[*of].arm.name));
            let doc = doc(&alias.meta.doc);
            quote! {
                #doc
                #[allow(non_upper_case_globals)]
                pub const #name: #id = #id::#of;
            }
        });
        let consts: Vec<TokenStream> = consts.collect();
        let consts = (!consts.is_empty()).then(|| quote! { impl #id { #(#consts)* } });
        let repr = match (numbers, signed) {
            (false, _) => quote! {},
            (true, true) => quote! { #[repr(i32)] },
            (true, false) => quote! { #[repr(u32)] },
        };
        quote! {
            #[wasm_bindgen(#(#attrs),*)]
            #[derive(Debug, Clone, Copy, PartialEq, Eq)]
            #repr
            pub enum #id {
                #(#arms),*
            }
            #consts
        }
    }
}

impl<'a> Gen<'a> {
    /// The enum `r` names in `cx`, where Rust declares no type for it.
    fn unit_less(&self, r: &TypeRef, cx: &Context<'_>) -> Option<(Location, EnumRef<'a>)> {
        let (loc, TypeDecl::Enum(decl)) = self.symbols.resolve_decl(&r.path, cx)? else {
            return None;
        };
        let lib = self.symbols.lib_of(&r.path, cx);
        if self.unit_enum(&loc, lib, decl).is_some() {
            return None;
        }
        let this = EnumRef {
            loc: Some(loc.clone()),
            lib,
            decl,
        };
        Some((loc, this))
    }

    /// The union of what the arms of the enum `this` at `loc` stand for,
    /// its bases' first, each type readable from any context, and the
    /// one type its arms all are. An enum that holds itself holds any
    /// value there, and one with an arm that stands for nothing has none.
    fn arms_of(&self, loc: &Location, this: EnumRef<'a>, how: Reading) -> Result<Type, Unread> {
        if self.reading.borrow().held.contains(loc) {
            return Ok(Type::Any);
        }
        let key = (loc.clone(), this.lib, how == Reading::Bound);
        if let Some(read) = self.reading.borrow().read.get(&key) {
            return read.clone();
        }
        let whole = self.reading.borrow().held.is_empty();
        self.reading.borrow_mut().held.push(loc.clone());
        let read = self.stated_arms(this, how);
        self.reading.borrow_mut().held.pop();
        if whole {
            self.reading.borrow_mut().read.insert(key, read.clone());
        }
        read
    }

    fn stated_arms(&self, this: EnumRef<'a>, how: Reading) -> Result<Type, Unread> {
        let flat = enums::flatten(&self.symbols, this).map_err(|_| None)?;
        let numbers = matches!(flat.shape, Shape::Carrier(_));
        let arm = |a: &FlatArm<'_>| -> Result<Type, Unread> {
            let cx = a.context();
            let payload = |t: &Type| {
                let t = self.symbols.absolute(t, &cx, &HashMap::new());
                self.read_enums(&t, &Context::default(), how, &Cell::new(false))
            };
            let literal = a.arm.meta.attrs.js.literal();
            let literal = literal.map(|l| Type::Lit(Literal::Str(l.to_string())));
            match (&a.arm.payload[..], how) {
                ([], _) if numbers => Ok(Type::Lit(Literal::Int(a.value))),
                ([], Reading::Bound) => literal.ok_or(None),
                ([], Reading::Declared) => Ok(literal.unwrap_or(Type::Any)),
                ([t], Reading::Declared) => Ok(payload(t)),
                ([t], Reading::Bound) => {
                    let t = payload(t);
                    let (cx, at) = (Context::default(), At::default());
                    self.binds(&t, &cx, &at, Pos::Ret).map_err(Some)?;
                    Ok(t)
                }
                (_, Reading::Bound) => Err(None),
                (ts, Reading::Declared) => Ok(Type::Tuple(ts.iter().map(payload).collect())),
            }
        };
        let mut arms: Vec<Type> = Vec::new();
        for a in &flat.arms {
            let a = arm(a)?;
            if !arms.contains(&a) {
                arms.push(a);
            }
        }
        Ok(match arms.len() {
            0 => Type::Any,
            1 => arms.remove(0),
            _ => Type::Union(arms),
        })
    }

    /// The type an enum Rust declares no type for reads as where a
    /// binding names it: [`Gen::arms_of`], or any value.
    pub(crate) fn as_arms(&self, loc: &Location, lib: Option<usize>, e: &'a Enum) -> Type {
        let this = EnumRef {
            loc: Some(loc.clone()),
            lib,
            decl: e,
        };
        let arms = self.arms_of(loc, this, Reading::Bound);
        arms.unwrap_or(Type::Any)
    }

    /// `t`, written in `cx`, with each enum Rust declares no type for as
    /// the union of its arms. `read` is set where it names one. An enum
    /// a member names that is any value stays the enum, as an empty
    /// around it is one any value doesn't hold.
    fn read_enums(&self, t: &Type, cx: &Context<'_>, how: Reading, read: &Cell<bool>) -> Type {
        t.map_named(&|r| {
            let (loc, this) = self.unit_less(r, cx)?;
            let held = self.reading.borrow().held.contains(&loc);
            match (self.arms_of(&loc, this, how), how) {
                (Err(_) | Ok(Type::Any), Reading::Bound) if !held => None,
                (arms, _) => {
                    read.set(true);
                    Some(arms.unwrap_or(Type::Any))
                }
            }
        })
    }

    /// Whether `t`, written in `cx`, names an enum that is any value.
    pub(crate) fn any_enum(&self, t: &Type, cx: &Context<'_>) -> bool {
        let Type::Named(r) = t else {
            return false;
        };
        let arms = |(loc, this)| self.arms_of(&loc, this, Reading::Bound);
        let named = self.unit_less(r, cx).map(arms);
        matches!(named, Some(Err(_) | Ok(Type::Any)))
    }

    /// The enum Rust declares no type for that `t`, written in `cx`,
    /// names under its empties.
    fn named_enum(&self, t: &Type, cx: &Context<'_>) -> Option<(Location, EnumRef<'a>)> {
        match t {
            Type::Nullable(inner, _) => self.named_enum(inner, cx),
            Type::Named(r) => self.unit_less(r, cx),
            _ => None,
        }
    }

    /// Why no binding takes the `union` parameter `p`, written in `cx`,
    /// where it is of an enum with an arm no binding states: that arm's
    /// type has none, or the arm isn't one type.
    pub(crate) fn unread_union(&self, p: &Param, cx: &Context<'_>) -> Option<Unbound> {
        let (loc, this) = self.named_enum(&p.ty, cx).filter(|_| p.union)?;
        let why = self.arms_of(&loc, this, Reading::Bound).err()?;
        Some(why.unwrap_or_else(|| format!("the `union` parameter `{}`", p.name)))
    }

    /// The IR with each enum Rust declares no type for read as the union
    /// of its arms wherever a type names it, so every binding reads the
    /// union: none where no type names one.
    pub(crate) fn enums_as_unions(&self, ir: &Ir) -> Option<Ir> {
        let read = Cell::new(false);
        let items = self.read_items(&ir.items, &Context::default(), &read);
        read.get().then(|| Ir {
            lib: ir.lib.clone(),
            with: ir.with.clone(),
            items,
        })
    }

    fn read_items(&self, items: &[Decl], cx: &Context<'_>, read: &Cell<bool>) -> Vec<Decl> {
        let declared = |t: &Type, cx: &Context<'_>| self.read_enums(t, cx, Reading::Declared, read);
        let each = |d: &Decl| match d {
            Decl::Namespace(n) => {
                let mut inner = cx.clone();
                inner.namespace.push(&n.name);
                Decl::Namespace(Namespace {
                    items: self.read_items(&n.items, &inner, read),
                    ..n.clone()
                })
            }
            Decl::Module(m) => {
                let inner = Context {
                    module: Some(&m.spec),
                    ..Context::default()
                };
                Decl::Module(Module {
                    items: self.read_items(&m.items, &inner, read),
                    ..m.clone()
                })
            }
            Decl::Class(c) => {
                let cx = cx.with_class(c);
                let parent = |r: &TypeRef| TypeRef {
                    path: r.path.clone(),
                    args: r.args.iter().map(|a| declared(a, &cx)).collect(),
                };
                let mut assoc = c.assoc.clone();
                for row in assoc.iter_mut().flat_map(|a| &mut a.rows) {
                    row.1 = declared(&row.1, &cx);
                }
                Decl::Class(Class {
                    tparams: self.read_tparams(&c.tparams, &cx, Reading::Declared, read),
                    extends: c.extends.iter().map(parent).collect(),
                    assoc,
                    members: self.read_members(&c.members, &cx, read),
                    ..c.clone()
                })
            }
            Decl::Enum(e) => Decl::Enum(Enum {
                members: self.read_members(&e.members, cx, read),
                ..e.clone()
            }),
            Decl::Alias(a) => {
                let cx = cx.with_tparams(&a.tparams);
                Decl::Alias(Alias {
                    tparams: self.read_tparams(&a.tparams, &cx, Reading::Declared, read),
                    ty: declared(&a.ty, &cx),
                    ..a.clone()
                })
            }
            Decl::Member(m) => Decl::Member(self.read_member(m, cx, read)),
        };
        items.iter().map(each).collect()
    }

    fn read_tparams(
        &self,
        tparams: &[TypeParam],
        cx: &Context<'_>,
        how: Reading,
        read: &Cell<bool>,
    ) -> Vec<TypeParam> {
        let ty = |t: &Type| self.read_enums(t, cx, how, read);
        let each = |p: &TypeParam| TypeParam {
            name: p.name.clone(),
            bound: p.bound.as_ref().map(|b| match b {
                Bound::Subtype(t) => Bound::Subtype(ty(t)),
                b => b.clone(),
            }),
            default: p.default.as_ref().map(ty),
        };
        tparams.iter().map(each).collect()
    }

    fn read_members(&self, members: &[Member], cx: &Context<'_>, read: &Cell<bool>) -> Vec<Member> {
        let members = members.iter().map(|m| self.read_member(m, cx, read));
        members.collect()
    }

    fn read_member(&self, m: &Member, cx: &Context<'_>, read: &Cell<bool>) -> Member {
        let cx = cx.with_tparams(&m.tparams);
        // A `union` parameter binds per arm, so one of an enum with an
        // arm no binding takes stays the enum, which nothing binds.
        let param = |p: &Param| match self.unread_union(p, &cx).is_some() {
            true => p.clone(),
            false => {
                let ty = self.read_enums(&p.ty, &cx, Reading::Bound, read);
                // Its one arm of any value takes the empties around it.
                let any = |r: &TypeRef| {
                    let any = p.union && self.any_enum(&Type::Named(r.clone()), &cx);
                    any.then(|| read.set(true)).map(|_| Type::Any)
                };
                Param {
                    ty: ty.map_named(&any),
                    ..p.clone()
                }
            }
        };
        Member {
            tparams: self.read_tparams(&m.tparams, &cx, Reading::Bound, read),
            params: m.params.iter().map(param).collect(),
            result: self.read_enums(&m.result, &cx, Reading::Bound, read),
            ..m.clone()
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::{rust, warnings, GenerateOptions};

    const PAYLOADS: &str = "class Foo {}\nclass Bar {}\nenum E { A(str); B(Foo); }\nenum Child extends E { C(Bar); }\nenum Wide: i64 { Big = 9223372036854775807; One = 1; }\nenum Mixed { @js(\"a\") A; B(f64); }\nenum Two { A(str, f64); B(Foo); }\n";

    fn said(ir: &str) -> String {
        warnings(&format!("ir 1;\n{PAYLOADS}{ir}"), &GenerateOptions::new())
    }

    #[test]
    fn an_enum_of_payloads_is_the_union_of_its_arms() {
        let out = check(
            &format!("{PAYLOADS}m(x: E, y: Wide, z: Mixed?): Child;\nget all(): arr<E>;"),
            &[
                "pub fn m(x: &JsValue, y: f64, z: Option<&JsValue>) -> StrOrFooOrBar;",
                "pub enum StrOrFooOrBar {\n    String(String),\n    Foo(Foo),\n    Bar(Bar),\n}",
                "pub static all: Vec<JsValue>;",
            ],
        );
        assert!(
            !out.contains("enum E") && !out.contains("enum Wide"),
            "{out}"
        );
    }

    #[test]
    fn a_union_parameter_binds_each_arm_of_its_enum() {
        check(
            &format!("{PAYLOADS}u(x: union Child, y: union Mixed);"),
            &[
                "pub fn u(x: &str, y: f64);",
                "pub fn u_with_foo(x: &Foo, y: f64);",
                "pub fn u_with_bar(x: &Bar, y: f64);",
                "pub fn u_a(x: &str) {\n    __u_a(x, \"a\")\n}",
            ],
        );
    }

    #[test]
    fn an_enum_with_an_arm_that_is_no_one_type_is_any_value() {
        check(
            &format!("{PAYLOADS}enum Lone {{ @fallback A(Any); }}\ntype Pair = (Two, E);\ntwo(x: Two, y: Two?, z: arr<Two?>): Two?;\nlone(x: Lone?, y: union Lone?): Lone;\npair(x: Pair);"),
            &[
                "pub fn two(x: &JsValue, y: Option<&JsValue>, z: &[JsValue]) -> JsValue;",
                "pub fn lone(x: Option<&JsValue>, y: &JsValue) -> JsValue;",
                "pub type Pair = ArrayTuple<(JsValue, JsValue)>;",
            ],
        );
    }

    #[test]
    fn an_enum_that_holds_itself_holds_any_value_there() {
        check(
            &format!("{PAYLOADS}enum Tree {{ Leaf(str); Fork(arr<Tree>); }}\nenum Loop {{ A(Loop); }}\ngrow(x: Tree): Tree?;\nturn(x: Loop?): Loop;"),
            &[
                "pub fn grow(x: &JsValue) -> Option<StrOrAnyArray>;",
                "pub fn turn(x: Option<&JsValue>) -> JsValue;",
            ],
        );
    }

    #[test]
    fn a_union_parameter_of_an_arm_no_binding_states_is_the_last_reason() {
        let said = said("enum Odd { A(Vec<i8>); B(Foo); }\ntwos(x: union Two);\nfirst(x: union Two, y: Vec<u8>);\nodd(x: union Odd);\nthrown(x: union Two): f64 throws E;");
        for reason in [
            "`twos`: no binding for the `union` parameter `x`; skipped",
            "`first`: no binding for the type `Vec<u8>`; skipped",
            "`odd`: no binding for the type `Vec<i8>`; skipped",
            "`thrown`: no binding for `throws E`, which isn't a throws enum; skipped",
        ] {
            assert!(said.contains(reason), "no `{reason}` in:\n{said}");
        }
    }

    #[test]
    fn a_throws_of_no_throws_enum_is_the_reason_after_the_result() {
        let ir = "result(): Vec<i8> throws Two;\nthrown(): (Foo | str) throws Two;";
        let said = said(ir);
        for reason in [
            "`result`: no binding for the type `Vec<i8>`; skipped",
            "`thrown`: no binding for `throws Two`, which isn't a throws enum; skipped",
        ] {
            assert!(said.contains(reason), "no `{reason}` in:\n{said}");
        }
        // Asking for the result leaves no enum of it behind.
        let out = rust(&format!("ir 1;\n{PAYLOADS}{ir}"), &GenerateOptions::new());
        assert!(!out.contains("FooOrStr"), "{out}");
    }

    #[test]
    fn an_enum_under_empties_is_a_list_element_under_mono() {
        let mono = GenerateOptions::new().experimental_generic_mono(true);
        let out = rust(
            "ir 1;\nenum N: i32 { A = 1; }\nenum S { @js(\"a\") A; @js(\"b\") B; }\nread(): arr<N?>;\nnull(): arr<S!>;\nboth(): arr<N?!>;\nwrite(x: arr<S?>, y: arr<N!>, z: arr<S?!>);",
            &mono,
        );
        for item in [
            "pub fn read() -> Vec<Option<N>>;",
            "pub fn null() -> Vec<Option<S>>;",
            "pub fn both() -> Vec<Nullable<Option<N>>>;",
            "pub fn write(x: &[Option<S>], y: &[Nullable<N>], z: &[Nullable<Option<S>>]);",
        ] {
            assert!(out.contains(item), "no `{item}` in:\n{out}");
        }
    }

    fn check(ir: &str, items: &[&str]) -> String {
        let out = rust(&format!("ir 1;\n{ir}"), &GenerateOptions::new());
        for item in items {
            assert!(out.contains(item), "no `{item}` in:\n{out}");
        }
        out
    }

    #[test]
    fn an_enum_has_the_arms_of_its_bases_first() {
        check(
            "enum Base { @js(\"x\") X; Y = .X; }\nenum Child extends Base { @js(\"z\") Z = 5; @js(\"w\") W; Other = .Y; }\nuse(c: Child): Child;",
            &[
                "pub enum Child {\n    X = \"x\",\n    Z = \"z\",\n    W = \"w\",\n}",
                "impl Child {\n    #[allow(non_upper_case_globals)]\n    pub const Y: Child = Child::X;\n    #[allow(non_upper_case_globals)]\n    pub const Other: Child = Child::X;\n}",
                "pub fn use_(c: Child) -> Child;",
            ],
        );
    }

    #[test]
    fn numbers_of_any_carrier_that_fit_32_bits_are_an_enum() {
        check(
            "enum Small: i8 { /// Lowest\n Lo = -3; Hi = 100; Top = .Hi; }\nenum Wide: u64 { One = 1; }\nenum Wider extends Wide { Two = 2; }\nuse(s: Small, w: Wider): arr<Wider>;",
            &[
                "#[repr(i32)]\npub enum Small {\n    #[doc = \" Lowest\"]\n    Lo = -3i32,\n    Hi = 100i32,\n}",
                "pub const Top: Small = Small::Hi;",
                "#[repr(u32)]\npub enum Wider {\n    One = 1u32,\n    Two = 2u32,\n}",
                "pub fn use_(s: Small, w: Wider) -> Vec<f64>;",
            ],
        );
    }

    #[test]
    fn a_string_enum_states_no_doc_and_no_unit_fallback() {
        let out = check(
            "enum Kind { /// Text\n @js(\"text\") Text; /// Usual\n Usual = .Text; @fallback Unknown; }\nuse(k: Kind);",
            &["pub enum Kind {\n    Text = \"text\",\n}"],
        );
        assert!(!out.contains("doc") && !out.contains("Unknown"), "{out}");
    }

    #[test]
    fn statics_bind_where_the_enum_is_held_whole() {
        let statics = "enum Level: i32 { Low = 0; static parse(s: str): Level; }";
        check(
            statics,
            &["pub mod level {", "pub fn parse(s: &str) -> super::Level;"],
        );
        let ir = format!(
            "module \"m\" {{ {statics}\n class C {{ get level(): Level; }}\n export {{ C }}; }}"
        );
        let options =
            GenerateOptions::new().roots(vec![ts_gen_abi::surface::Root::Module("m".into())]);
        let out = rust(&format!("ir 1;\n{ir}"), &options);
        assert!(
            out.contains("pub enum Level") && !out.contains("parse"),
            "{out}"
        );
    }

    #[test]
    fn a_namespace_an_enum_merges_with_holds_its_statics() {
        check(
            "enum Level: i32 { Low = 0; static parse(s: str): Level; }\nnamespace Level { interface Options {} }",
            &["pub enum Level {\n    Low = 0u32,\n}\npub mod level {", "pub type Options;\n    }\n    #[wasm_bindgen]\n    extern \"C\" {\n        #[wasm_bindgen(js_namespace = \"Level\")]\n        pub fn parse(s: &str) -> super::Level;"],
        );
    }
}
