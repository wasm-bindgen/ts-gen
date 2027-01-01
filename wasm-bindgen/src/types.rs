//! IR types as Rust types: one function per form of type, by the
//! position the type is in and the generics configuration.

use proc_macro2::TokenStream;
use quote::quote;
use ts_gen_abi::ir::{Literal, Scalar, Type, TypeParam, TypeRef};
use ts_gen_abi::keyed;
use ts_gen_abi::resolve::{Context, Target, TypeDecl};

use crate::names::{cased, ident, At};
use crate::naming::Kind;
use crate::sequences::container;
use crate::Gen;

/// Where a type is written in a binding.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Pos {
    /// A parameter: handles are borrowed.
    Arg,
    /// A parameter under an `Option`: its strings are named, as `None`
    /// would leave an `impl` nothing to infer it from.
    Opt,
    /// A result or a getter: owned, strings and lists as Rust's.
    Ret,
    /// A result with its strings and string lists as JS handles: the
    /// `_js_string` variant.
    RetJs,
    /// An argument of a type the IR declares: native under mono, a JS
    /// handle erased.
    Param,
    /// [`Pos::Param`] in a `_js_string` variant: its strings are handles.
    ParamJs,
    /// An element of a JS container (`Array`, `Promise`, `Map`): a JS
    /// handle.
    Inner,
    /// [`Pos::Inner`] of an argument under mono: a string is any string.
    InnerArg,
    /// An element of a slice or a `Vec`.
    Elem,
    /// [`Pos::Elem`] of an argument under mono: a list inside it holds
    /// any string.
    ElemArg,
}

/// What a type or member has no binding for, as its warning says it.
pub(crate) type Unbound = String;

/// Why a union written where a type is has no binding: every union Rust
/// binds is an enum the IR declares.
pub(crate) const UNDECLARED: &str = "a union the IR declares no enum for";

impl<'a> Gen<'a> {
    fn mono(&self) -> bool {
        self.options.experimental_generic_mono
    }

    /// Whether `pos` holds a primitive as Rust's own type.
    fn native(&self, pos: Pos) -> bool {
        match pos {
            Pos::Arg | Pos::Opt | Pos::Ret | Pos::RetJs | Pos::Elem | Pos::ElemArg => true,
            Pos::Param | Pos::ParamJs => self.mono(),
            Pos::Inner | Pos::InnerArg => false,
        }
    }

    /// The Rust type of `t`, written in `cx` and emitted at `at`.
    pub(crate) fn ty(
        &self,
        t: &Type,
        cx: &Context<'_>,
        at: &At<'_>,
        pos: Pos,
    ) -> Result<TokenStream, Unbound> {
        match t {
            Type::Unit => Ok(match pos {
                Pos::Param | Pos::ParamJs if self.mono() => quote! { () },
                _ => quote! { Undefined },
            }),
            Type::Scalar(s) | Type::ScalarBox(s) => Ok(self.scalar(*s, pos)),
            Type::Str | Type::StrBox => Ok(self.str(pos)),
            Type::Any => Ok(handle(quote! { JsValue }, pos)),
            Type::Named(r) => self.named(r, cx, at, pos),
            Type::Nullable(..) => self.nullable(t, cx, at, pos),
            Type::Array(elem) | Type::ArrBox(elem) => self.array(elem, cx, at, pos),
            Type::Future(value, _) => {
                let value = self.promised(value, cx, at, pos)?;
                Ok(handle(container(quote! { Promise }, &[value]), pos))
            }
            Type::Never => Ok(handle(quote! { JsValue }, pos)),
            Type::BigInt | Type::BigIntBox => Ok(handle(quote! { BigInt }, pos)),
            Type::UnitBox => Err("the type `Unit`".into()),
            Type::Buffer => self.buffer(pos),
            Type::Vec(_) | Type::VecBox(_) | Type::View { .. } => self.typed_array(t, pos),
            Type::Tuple(elems) | Type::TupleBox(elems) => self.tuple(elems, cx, at, pos),
            Type::Fn(f) => self.function(f, cx, at, pos),
            Type::Lit(l) => self.ty(&keyed::base(l), cx, at, pos),
            // With its key erased, a lookup is the type the IR states.
            Type::Index(m, k, _) => match self.marker_value(m, k, cx, at) {
                Some(value) => Ok(handle(value, pos)),
                None => self.ty(&keyed::erased(&self.symbols, t, cx), cx, at, pos),
            },
            Type::Union(_) => Err(UNDECLARED.into()),
        }
    }

    /// What `ask` finds, asked of what no binding may come to state:
    /// the enums, the imports and the warnings of stating it are not
    /// the output's.
    pub(crate) fn asked<T>(&self, ask: impl FnOnce() -> T) -> T {
        let unions = self.unions.borrow().clone();
        let uses = self.uses.borrow().clone();
        let diagnostics = self.diagnostics.borrow().clone();
        let found = ask();
        *self.unions.borrow_mut() = unions;
        *self.uses.borrow_mut() = uses;
        *self.diagnostics.borrow_mut() = diagnostics;
        found
    }

    /// Whether `t` has a Rust type, [asked](Gen::asked).
    pub(crate) fn binds(
        &self,
        t: &Type,
        cx: &Context<'_>,
        at: &At<'_>,
        pos: Pos,
    ) -> Result<(), Unbound> {
        self.asked(|| self.ty(t, cx, at, pos).map(|_| ()))
    }

    fn str(&self, pos: Pos) -> TokenStream {
        match pos {
            Pos::Arg | Pos::InnerArg if self.mono() => {
                quote! { impl ::wasm_bindgen::JsStringLike }
            }
            Pos::Arg | Pos::Opt => quote! { &str },
            Pos::RetJs | Pos::ParamJs => quote! { JsString },
            pos if self.native(pos) => quote! { String },
            _ => quote! { JsString },
        }
    }

    fn scalar(&self, s: Scalar, pos: Pos) -> TokenStream {
        let id = match (s, self.native(pos)) {
            (Scalar::Bool, false) => ident("Boolean"),
            (Scalar::I64 | Scalar::U64, false) => ident("BigInt"),
            (_, false) => ident("Number"),
            (Scalar::I53, true) => return quote! { ::wasm_bindgen::SafeInteger<i64> },
            (Scalar::U53, true) => return quote! { ::wasm_bindgen::SafeInteger<u64> },
            (Scalar::F16, true) => ident("f64"),
            (s, true) => ident(s.name()),
        };
        quote! { #id }
    }

    fn array(
        &self,
        elem: &Type,
        cx: &Context<'_>,
        at: &At<'_>,
        pos: Pos,
    ) -> Result<TokenStream, Unbound> {
        let listed = |elem: TokenStream| match pos {
            Pos::Arg | Pos::Opt => quote! { &[#elem] },
            _ => quote! { Vec<#elem> },
        };
        // A boxed string, an alias of one or a key is as much a string.
        let string = matches!(self.symbols.head(elem, cx), Type::Str | Type::StrBox)
            || keyed::is_key(&self.symbols, elem, cx);
        match pos {
            Pos::Arg if string && self.mono() => {
                Ok(quote! { &[impl ::wasm_bindgen::JsStringLike] })
            }
            Pos::Arg | Pos::Opt | Pos::Ret => {
                // A `null` alone is `None` only where it is read.
                let (_, undefined, null) = self.symbols.empties(elem, cx);
                let at_elem = match (pos, self.mono()) {
                    (Pos::Arg, true) => Pos::ElemArg,
                    (Pos::Opt, true) if null && !undefined => Pos::ElemArg,
                    _ => Pos::Elem,
                };
                Ok(listed(self.ty(elem, cx, at, at_elem)?))
            }
            Pos::RetJs if string => Ok(quote! { Array<JsString> }),
            Pos::RetJs => self.array(elem, cx, at, Pos::Ret),
            Pos::ElemArg | Pos::InnerArg => {
                let elem = self.ty(elem, cx, at, Pos::InnerArg)?;
                Ok(container(quote! { Array }, &[elem]))
            }
            Pos::Param | Pos::ParamJs | Pos::Inner | Pos::Elem => {
                let elem = self.ty(elem, cx, at, Pos::Inner)?;
                Ok(container(quote! { Array }, &[elem]))
            }
        }
    }

    fn named(
        &self,
        r: &TypeRef,
        cx: &Context<'_>,
        at: &At<'_>,
        pos: Pos,
    ) -> Result<TokenStream, Unbound> {
        match self.symbols.resolve(&r.path, cx) {
            Some(Target::TypeParam)
                if keyed::is_key(&self.symbols, &Type::Named(r.clone()), cx) =>
            {
                self.ty(&Type::Str, cx, at, pos)
            }
            Some(Target::TypeParam) => {
                let id = cased(Kind::Type, &r.path.segments[0]);
                Ok(match pos {
                    Pos::Arg if !self.mono() => quote! { &#id },
                    _ => quote! { #id },
                })
            }
            Some(Target::Decl(loc, decl)) => {
                let lib = self.symbols.lib_of(&r.path, cx);
                // Another crate's type: a lib's, or the stand-in for one.
                let stub = matches!(decl, TypeDecl::Class(c) if self.stands_for_external(c, loc));
                let foreign = lib.is_some() || stub;
                if let Some(t) = self.built_in(loc, decl, foreign, r, cx, at, pos) {
                    return t;
                }
                if let TypeDecl::Alias(a) = decl {
                    return self.alias_ref(r, loc, a, lib, cx, at, pos);
                }
                let path = self.type_path(loc, decl, lib, cx, at)?;
                match decl {
                    // An external mapped as generic (`Fetcher<T>=…`) keeps
                    // its arguments, each as a generic argument is written.
                    TypeDecl::Class(_) if stub && self.generic_external(loc) => {
                        let args = r
                            .args
                            .iter()
                            .map(|a| self.ty(a, cx, at, Pos::Inner))
                            .collect::<Result<Vec<_>, _>>()?;
                        Ok(handle(container(path, &args), pos))
                    }
                    // Another crate's type is named bare: `js_sys` has the
                    // containers [`Gen::built_in`] reads, and no other.
                    TypeDecl::Class(_) if foreign && !r.args.is_empty() => {
                        let name = r.path.segments.join(".");
                        self.warn(format!(
                            "generic type arguments on `{name}<...>` are not emitted (target is \
                             not a locally-declared generic type), using bare `{name}`"
                        ));
                        Ok(handle(path, pos))
                    }
                    TypeDecl::Class(c) => {
                        let inside = match lib {
                            Some(_) => Pos::Inner,
                            None if matches!(pos, Pos::RetJs | Pos::ParamJs) => Pos::ParamJs,
                            None => Pos::Param,
                        };
                        let args = self.type_args(r, &c.tparams, cx, at, inside, None)?;
                        Ok(handle(quote! { #path #args }, pos))
                    }
                    TypeDecl::Enum(e) => match self.carried(loc, lib, e) {
                        Some(carried) => self.enum_at(path, &carried, cx, at, pos),
                        None => self.payload_enum_at(path, loc, lib, e, cx, at, pos),
                    },
                    TypeDecl::Alias(_) => unreachable!("an alias is read before its path"),
                }
            }
            Some(Target::Assoc) => match cx.assoc(&r.path) {
                Some(a) => self.assoc(a, cx, at, pos),
                None => Err("an associated type with no row".into()),
            },
            Some(Target::Err) => Err("a throws enum as a type".into()),
            None => {
                let name = r.path.segments.join(".");
                Err(format!("`{name}`, which the IR doesn't declare"))
            }
        }
    }

    /// An enum that is no unit enum, named `path`, at `pos`: itself where
    /// it crosses as its value, borrowed as a parameter, and any value
    /// elsewhere. One whose arms are all one Rust type is that type. One of numbers that don't fit is a number, and one with
    /// an arm no binding states any value.
    #[allow(clippy::too_many_arguments)]
    fn payload_enum_at(
        &self,
        path: TokenStream,
        loc: &ts_gen_abi::resolve::Location,
        lib: Option<usize>,
        e: &'a ts_gen_abi::ir::Enum,
        cx: &Context<'_>,
        at: &At<'_>,
        pos: Pos,
    ) -> Result<TokenStream, Unbound> {
        if self.wide_enum(loc, lib, e) {
            return self.ty(&Type::Scalar(Scalar::F64), cx, at, pos);
        }
        let any = handle(quote! { JsValue }, pos);
        if self.reading_enum(loc) || self.payload_arms(loc, lib, e).is_none() {
            return Ok(any);
        }
        if let Some(one) = self.sole_arm(loc, lib, e) {
            return self.ty(&one, &Context::default(), at, pos);
        }
        Ok(match pos {
            Pos::Ret | Pos::RetJs | Pos::Arg | Pos::Opt => handle(path, pos),
            Pos::Elem | Pos::ElemArg => path,
            _ => any,
        })
    }

    /// The default `d` of a type parameter, as the declaration states it
    /// and a use at the default names it: nothing, or an empty, is the
    /// handle holding it, and a box the class of its value. An `element`
    /// is of a family's bound, and no default the IR declares.
    pub(crate) fn default_arg(
        &self,
        d: &Type,
        element: bool,
        cx: &Context<'_>,
        at: &At<'_>,
    ) -> Result<TokenStream, Unbound> {
        match unboxed(d) {
            d @ (Type::Unit | Type::Nullable(..)) => self.ty(&d, cx, at, Pos::Inner),
            // Only a primitive is native under mono: an enum declared as
            // the default is the string it is without it.
            d if !element && self.is_enum(&d, cx) => self.ty(&d, cx, at, Pos::Inner),
            d => self.ty(&d, cx, at, Pos::Param),
        }
    }

    /// The type parameters of a declaration, as it declares them:
    /// each with its default, `JsValue` where it has none.
    pub(crate) fn declared_tparams(
        &self,
        tparams: &[TypeParam],
        family: Option<&crate::families::Family>,
        cx: &Context<'_>,
        at: &At<'_>,
    ) -> Result<TokenStream, Unbound> {
        if tparams.is_empty() {
            return Ok(quote! {});
        }
        let mut out = Vec::new();
        for p in tparams {
            let id = cased(Kind::Type, &p.name);
            let element = family.is_some_and(|f| f.param == p.name);
            let default = match crate::families::Family::default(family, p) {
                // A default with no type is any value, as none is.
                Some(d) => self
                    .default_arg(d, element, cx, at)
                    .unwrap_or_else(|_| quote! { JsValue }),
                None => quote! { JsValue },
            };
            out.push(match self.mono() {
                true => quote! { #id = #default },
                false => quote! { #id: ::wasm_bindgen::JsGeneric = #default },
            });
        }
        Ok(quote! { <#(#out),*> })
    }
}

/// A constant of the number scalar `s` as its Rust type and its literal,
/// or none where `value` is no number of it. The type is the primitive a
/// direct position reads, and for a safe integer the integer its
/// `SafeInteger` holds and compares with: a literal is none of that. The
/// literal has no suffix, and a float's its point or exponent.
pub(crate) fn constant(s: Scalar, value: &Literal) -> Option<(syn::Ident, TokenStream)> {
    let (ty, float) = match s {
        _ if !s.holds(value) => return None,
        Scalar::I53 => ("i64", false),
        Scalar::U53 => ("u64", false),
        Scalar::F16 | Scalar::F64 => ("f64", true),
        Scalar::F32 => ("f32", true),
        s => (s.name(), false),
    };
    let spelled = match value {
        Literal::Int(n) if float => format!("{n}.0"),
        Literal::Int(n) => n.to_string(),
        // The shortest literal that reads back as the `f32`.
        Literal::Float(f) if s == Scalar::F32 => format!("{:?}", f.0 as f32),
        Literal::Float(f) if float => format!("{:?}", f.0),
        _ => return None,
    };
    Some((ident(ty), spelled.parse().ok()?))
}

/// The default `d` of a type parameter with each box in it as its
/// value, whose class a type argument names.
pub(crate) fn unboxed(d: &Type) -> Type {
    d.map(&|t| match t {
        Type::VecBox(elem) => Some(Type::Vec(elem.clone())),
        Type::UnitBox => Some(Type::Unit),
        _ => None,
    })
}

/// A JS handle: borrowed as a parameter.
pub(crate) fn handle(path: TokenStream, pos: Pos) -> TokenStream {
    match pos {
        Pos::Arg | Pos::Opt => quote! { &#path },
        _ => path,
    }
}

#[cfg(test)]
mod tests {
    use crate::{rust, GenerateOptions};

    #[test]
    fn a_constant_is_the_primitive_of_its_scalar_and_a_literal_of_it() {
        let constants = [
            ("i8", "-128", "i8", "-128"),
            ("u8", "255", "u8", "255"),
            ("i16", "-32768", "i16", "-32768"),
            ("u16", "65535", "u16", "65535"),
            ("i32", "-2147483648", "i32", "-2147483648"),
            ("u32", "4294967295", "u32", "4294967295"),
            ("i53", "-9007199254740991", "i64", "-9007199254740991"),
            ("u53", "9007199254740991", "u64", "9007199254740991"),
            ("i64", "-9223372036854775808", "i64", "-9223372036854775808"),
            ("u64", "9223372036854775807", "u64", "9223372036854775807"),
            ("f16", "0.5", "f64", "0.5"),
            ("f16", "-65504", "f64", "-65504.0"),
            ("f32", "16777216", "f32", "16777216.0"),
            ("f32", "0.10000000149011612", "f32", "0.1"),
            ("f32", "3.4028234663852886e38", "f32", "3.4028235e38"),
            ("f64", "1", "f64", "1.0"),
            ("f64", "-1", "f64", "-1.0"),
            ("f64", "0", "f64", "0.0"),
            ("f64", "0.5", "f64", "0.5"),
            ("f64", "-0.5", "f64", "-0.5"),
            ("f64", "4294967296", "f64", "4294967296.0"),
            ("f64", "9007199254740991", "f64", "9007199254740991.0"),
            ("f64", "1e21", "f64", "1e21"),
            (
                "f64",
                "1.7976931348623157e308",
                "f64",
                "1.7976931348623157e308",
            ),
            ("f64", "5e-324", "f64", "5e-324"),
        ];
        let members = constants.iter().enumerate();
        let members = members.map(|(i, (ty, value, ..))| format!("const C{i}: {ty} = {value};"));
        let ir = format!("ir 1;\n{}", members.collect::<Vec<_>>().join("\n"));
        for mono in [false, true] {
            let options = GenerateOptions::new().experimental_generic_mono(mono);
            let out = rust(&ir, &options);
            for (i, (.., ty, value)) in constants.iter().enumerate() {
                let item = format!("pub const C{i}: {ty} = {value};");
                assert!(out.contains(&item), "no `{item}` in:\n{out}");
            }
        }
    }
}
