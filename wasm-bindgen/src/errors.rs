//! What a binding fails with: the error classes the IR's throws enums
//! match as the `E` of a `Result`, and `--error-enum`'s enum of them all.

use std::cmp::Reverse;

use proc_macro2::TokenStream;
use quote::quote;
use ts_gen_abi::enums::{self, EnumRef};
use ts_gen_abi::ir::{ClassKind, Decl, Enum, JsEntry, Member, MemberKind, Path, Type, TypeRef};
use ts_gen_abi::resolve::{Context, Location, Target, TypeDecl};

use crate::names::{ident, At};
use crate::naming::{rustify, Kind};
use crate::types::{Pos, Unbound};
use crate::Gen;

/// The built-in error classes, which all extend `Error`.
const ERROR_CLASSES: &[&str] = &[
    "TypeError",
    "RangeError",
    "SyntaxError",
    "ReferenceError",
    "EvalError",
    "URIError",
    "AggregateError",
    "DOMException",
];

/// What a call fails with.
pub(crate) struct Failure {
    /// The `E` of the `Result` its catching bindings return.
    pub(crate) error: TokenStream,
    /// Whether the IR names its classes: a getter or a setter catches
    /// only then, `--fallible` aside.
    pub(crate) typed: bool,
}

/// A class of an error's ancestry: a declaration of the IR, or the name
/// of a class another crate declares.
#[derive(Clone)]
pub(crate) enum Kin<'g> {
    Declared(&'g Location, TypeDecl<'g>),
    Named(String),
}

impl PartialEq for Kin<'_> {
    fn eq(&self, other: &Kin<'_>) -> bool {
        match (self, other) {
            (Kin::Declared(a, _), Kin::Declared(b, _)) => a == b,
            (Kin::Named(a), Kin::Named(b)) => a == b,
            _ => false,
        }
    }
}

/// An error class a throws enum matches.
struct Thrown<'g> {
    /// The class as the IR writes it, under the name it is declared as.
    path: String,
    /// The class as its arm writes it, in the enum `home`.
    class: Path,
    home: EnumRef<'g>,
    /// The class, then its ancestors up to `Object`.
    lineage: Vec<Kin<'g>>,
    /// Whether a type of the output, or another crate's, binds it.
    bindable: bool,
}

/// Whether `e` is a throws enum (IR.md §15): one extending `err`, or one
/// of messages with its own fallback.
pub(crate) fn throws_enum(e: &Enum) -> bool {
    e.extends.iter().any(Path::is_err)
        || e.arms.last().is_some_and(|a| a.meta.attrs.fallback)
            && e.arms.iter().all(|a| a.payload == [Type::StrBox])
}

/// The class an arm tests a thrown value for.
fn class_of(js: &[JsEntry]) -> Option<&Path> {
    js.iter().find_map(|j| match j {
        JsEntry::Instance(preds) => preds.first().and_then(|p| p.of.as_ref()),
        _ => None,
    })
}

impl<'a> Gen<'a> {
    /// `class`, written in `cx`, and its ancestors by their first parents.
    /// A class the IR doesn't declare has the built-in table's.
    pub(crate) fn lineage(&self, class: &Path, cx: &Context<'_>, depth: usize) -> Vec<Kin<'_>> {
        let declared = match self.symbols.resolve(class, cx) {
            Some(Target::Decl(loc, decl @ TypeDecl::Class(c)))
                if self.symbols.lib_of(class, cx).is_none()
                    && !self.stands_for_external(c, loc) =>
            {
                Some((loc, decl, c))
            }
            _ => None,
        };
        let object = || Kin::Named("Object".into());
        match declared {
            Some((loc, decl, c)) => {
                let mut out = vec![Kin::Declared(loc, decl)];
                match c.extends.first() {
                    Some(parent) if depth < 32 => {
                        let home = loc.context().with_class(c);
                        out.extend(self.lineage(&parent.path, &home, depth + 1));
                    }
                    _ => out.push(object()),
                }
                out
            }
            None => {
                let name = class.segments.last().cloned().unwrap_or_default();
                let mut out = vec![Kin::Named(name.clone())];
                if ERROR_CLASSES.contains(&name.as_str()) {
                    out.push(Kin::Named("Error".into()));
                }
                if name != "Object" {
                    out.push(object());
                }
                out
            }
        }
    }

    /// The Rust type of the error class `thrown`, named from `at`. A
    /// class declared nowhere is another crate's, by name. Only a class
    /// a binding fails with is asked for its type: one no crate declares
    /// is an error where the output names it.
    fn class_type(&self, thrown: &Thrown<'_>, at: &At<'_>) -> Result<TokenStream, Unbound> {
        let cx = &thrown.home.context();
        if self.symbols.resolve(&thrown.class, cx).is_none() {
            return Ok(self.undeclared(&thrown.class));
        }
        let named = Type::Named(TypeRef {
            path: thrown.class.clone(),
            args: Vec::new(),
        });
        self.ty(&named, cx, at, Pos::Ret)
    }

    /// The error class `class`, an arm of the enum `home`.
    fn thrown<'g>(&'g self, class: &Path, home: &EnumRef<'g>) -> Thrown<'g> {
        let cx = &home.context();
        let lineage = self.lineage(class, cx, 0);
        let bindable = match (&lineage[0], self.symbols.resolve_decl(class, cx)) {
            (Kin::Declared(..), _) => true,
            (_, Some((loc, _))) => self.external_of(&loc).is_some(),
            (_, None) => {
                let loc = Location {
                    module: None,
                    path: class.segments.clone(),
                };
                self.external_of(&loc).is_some()
            }
        };
        // A class the IR names past a built-in name is said as declared.
        let mut path = class.segments.clone();
        if let Some(last) = path.last_mut() {
            *last = crate::scopes::declared_name(last).to_string();
        }
        Thrown {
            path: path.join("."),
            class: class.clone(),
            home: home.clone(),
            lineage,
            bindable,
        }
    }

    /// The classes the throws enum `path` names in `cx` declares arms
    /// for: none for `err`, which is untyped.
    fn classes(&self, path: &Path, cx: &Context<'_>) -> Result<Vec<Thrown<'_>>, Unbound> {
        if path.is_err() {
            return Ok(Vec::new());
        }
        let Some(e) = enums::resolve(&self.symbols, path, cx).filter(|e| throws_enum(e.decl))
        else {
            let path = path.segments.join(".");
            return Err(format!("`throws {path}`, which isn't a throws enum"));
        };
        let own = e.decl.arms.iter().filter(|a| !a.meta.attrs.fallback);
        let classes = own.filter_map(|a| class_of(&a.meta.attrs.js));
        Ok(classes.map(|c| self.thrown(c, &e)).collect())
    }

    /// The nearest class every one of `thrown` is: the class itself where
    /// they are one, `JsValue` where they share only `Object`.
    fn nearest(&self, thrown: &[Thrown<'_>], at: &At<'_>) -> Result<TokenStream, Unbound> {
        let first = &thrown[0];
        if thrown.iter().all(|t| t.lineage[0] == first.lineage[0]) {
            return self.class_type(first, at);
        }
        let shared = |k: &&Kin<'_>| thrown.iter().all(|t| t.lineage.contains(k));
        match first.lineage.iter().find(shared) {
            Some(Kin::Declared(loc, decl)) => self.type_path(loc, *decl, None, &at.cx(), at),
            Some(Kin::Named(name)) if name != "Object" => {
                Ok(self.undeclared(&Path::new([name.as_str()])))
            }
            _ => {
                let classes: Vec<&str> = thrown.iter().map(|t| t.path.as_str()).collect();
                self.warn(format!(
                    "union `{}` has no common supertype, erased to JsValue",
                    classes.join(" | ")
                ));
                Ok(quote! { JsValue })
            }
        }
    }

    /// What a call of `m` fails with, or none for one that never does:
    /// what it throws and what the future it returns rejects with, which
    /// Rust has one error for. `cx` is where its types are written.
    pub(crate) fn fails(
        &self,
        m: &Member,
        cx: &Context<'_>,
        at: &At<'_>,
    ) -> Result<Option<Failure>, Unbound> {
        // A property read hands its promise on: only the read fails.
        let read = matches!(m.kind, MemberKind::Get(_));
        let rejects = match &m.result {
            Type::Future(_, p) if !p.is_never() && !read => Some(p),
            _ => None,
        };
        let classes = |p: &Path| self.classes(p, cx);
        let thrown = match (&m.throws, rejects) {
            (None, None) => return Ok(None),
            (Some(t), Some(r)) => classes(t).and_then(|mut thrown| {
                let rejected = classes(r)?;
                Ok(match thrown.is_empty() || rejected.is_empty() {
                    true => Vec::new(),
                    false => {
                        thrown.extend(rejected);
                        thrown
                    }
                })
            }),
            (Some(p), None) | (None, Some(p)) => classes(p),
        };
        let thrown = thrown?;
        if thrown.is_empty() {
            let error = self.error_type();
            return Ok(Some(Failure {
                error,
                typed: false,
            }));
        }
        let error = match &self.options.error_enum {
            Some(name) => {
                let name = ident(name);
                quote! { #name }
            }
            None => self.nearest(&thrown, at)?,
        };
        Ok(Some(Failure { error, typed: true }))
    }

    /// [`Gen::fails`], but a result no binding returns is the reason
    /// before a `throws` no binding catches, except of an accessor.
    pub(crate) fn fails_after_result(
        &self,
        m: &Member,
        cx: &Context<'_>,
        at: &At<'_>,
    ) -> Result<Option<Failure>, Unbound> {
        let cx = &crate::generics::inside(cx, m);
        let failure = self.fails(m, cx, at);
        if failure.is_err() && matches!(m.kind, MemberKind::Method(_) | MemberKind::New(_)) {
            self.binds(&m.result, cx, at, Pos::Ret)?;
        }
        failure
    }

    /// Whether the binding of the setter `m`, written in `cx`, catches:
    /// the classes the IR names, and under `--fallible` whatever it
    /// states, as a getter's does.
    pub(crate) fn setter_catches(&self, m: &Member, cx: &Context<'_>, at: &At<'_>) -> bool {
        let failure = self.asked(|| self.fails_after_result(m, cx, at));
        let caught = |f: Failure| f.typed || self.options.fallible;
        failure.ok().flatten().is_some_and(caught)
    }

    /// Whether `m`, written in `cx`, throws an enum with an error class of
    /// its own, or returns a future that rejects with one.
    fn names_class(&self, m: &Member, cx: &Context<'_>) -> bool {
        let rejects = match &m.result {
            Type::Future(_, p) => Some(p),
            _ => None,
        };
        let named = |p: &Path| {
            let thrown = enums::resolve(&self.symbols, p, cx).filter(|_| !p.is_err());
            thrown.is_some_and(|e| {
                let mut arms = e.decl.arms.iter();
                arms.any(|a| class_of(&a.meta.attrs.js).is_some())
            })
        };
        m.throws.iter().chain(rejects).any(named)
    }

    /// Whether a member `items` give the output, bound or not, names an
    /// error class in what it fails with.
    fn names_thrown(&self, items: &[Decl], at: &At<'_>) -> bool {
        items.iter().any(|d| match d {
            Decl::Member(m) => {
                !m.export
                    && self.surface.value(&at.loc(m.kind.name().unwrap_or("")))
                    && self.names_class(m, &at.cx())
            }
            Decl::Enum(e) => self.surface.ty(&at.loc(&e.name)).is_some_and(|held| {
                let fails = |m: &Member| held.keeps(m) && self.names_class(m, &at.cx());
                e.members.iter().any(fails)
            }),
            Decl::Class(c) => self.surface.ty(&at.loc(&c.name)).is_some_and(|held| {
                let cx = at.cx().with_class(c);
                let fails = |m: &Member| held.keeps(m) && self.names_class(m, &cx);
                c.members.iter().any(fails)
            }),
            Decl::Namespace(n) => self.names_thrown(&n.items, &at.inside(&n.name)),
            Decl::Module(m) => {
                let inner = At {
                    module: Some(&m.spec),
                    ns: Vec::new(),
                };
                self.names_thrown(&m.items, &inner)
            }
            Decl::Alias(_) => false,
        })
    }

    /// Each enum a member of `items` throws or a future rejects with, in
    /// the IR's order.
    fn throws_enums<'i>(&'i self, items: &'i [Decl], at: &At<'i>, out: &mut Vec<EnumRef<'i>>) {
        fn futures<'t>(t: &'t Type, out: &mut Vec<&'t Path>) {
            match t {
                Type::Future(t, e) => {
                    out.push(e);
                    futures(t, out);
                }
                Type::Array(t) | Type::Nullable(t, _) => futures(t, out),
                Type::Tuple(ts) | Type::TupleBox(ts) => ts.iter().for_each(|t| futures(t, out)),
                Type::Named(r) => r.args.iter().for_each(|t| futures(t, out)),
                _ => {}
            }
        }
        let member = |m: &'i Member, out: &mut Vec<EnumRef<'i>>| {
            let mut paths: Vec<&Path> = m.throws.iter().collect();
            futures(&m.result, &mut paths);
            for path in paths {
                let Some(e) = enums::resolve(&self.symbols, path, &at.cx()) else {
                    continue;
                };
                if !out.iter().any(|seen| std::ptr::eq(seen.decl, e.decl)) {
                    out.push(e);
                }
            }
        };
        for d in items {
            match d {
                Decl::Member(m) => member(m, out),
                Decl::Class(c) => c.members.iter().for_each(|m| member(m, out)),
                Decl::Namespace(n) => self.throws_enums(&n.items, &at.inside(&n.name), out),
                Decl::Module(m) => {
                    let inner = At {
                        module: Some(&m.spec),
                        ns: Vec::new(),
                    };
                    self.throws_enums(&m.items, &inner, out)
                }
                Decl::Enum(_) | Decl::Alias(_) => {}
            }
        }
    }

    /// `--error-enum`'s enum `name`: a variant for each error class the
    /// throws enums of `items` match, `Other` for any other thrown value,
    /// and the conversions `catch` and `?` need. `From<JsValue>` tests the
    /// classes in the variants' order.
    pub(crate) fn error_enum(&self, name: &str, items: &'a [Decl]) -> TokenStream {
        let top = At::default();
        let lib = Context {
            module: self.lib_name,
            ..Context::default()
        };
        let declares = |cx: &Context<'_>| {
            let path = Path::new([name]);
            self.symbols.resolve(&path, cx).is_some() && self.symbols.lib_of(&path, cx).is_none()
        };
        if declares(&top.cx()) || declares(&lib) {
            self.error(format!(
                "--error-enum name `{name}` collides with a declared type; pass a different name"
            ));
        }
        let mut enums = Vec::new();
        self.throws_enums(items, &top, &mut enums);
        // An untyped throw names no class, nor does an enum that only
        // extends `err`: the classes `err` matches are variants only
        // where a member of the output throws a class by name.
        if !self.names_thrown(items, &top) {
            enums.clear();
        }
        let mut classes: Vec<Thrown<'_>> = Vec::new();
        for e in &enums {
            let Ok(flat) = enums::flatten(&self.symbols, e.clone()) else {
                continue;
            };
            for arm in &flat.arms {
                // An arm with no class, `err`'s fallback, matches `Error`.
                let error = Path::new(["Error"]);
                let thrown = match class_of(&arm.arm.meta.attrs.js) {
                    Some(class) => self.thrown(class, &arm.owner),
                    None if arm.is_fallback() => self.thrown(&error, &EnumRef::err()),
                    None => continue,
                };
                if !classes.iter().any(|c| c.lineage[0] == thrown.lineage[0]) {
                    classes.push(thrown);
                }
            }
        }
        let mut used = vec!["Other".to_string()];
        let mut variants: Vec<(String, TokenStream, &Thrown<'_>)> = Vec::new();
        for class in &classes {
            let path = &class.path;
            let ty = match class.bindable.then(|| self.class_type(class, &top)) {
                Some(Ok(ty)) => ty,
                _ => {
                    self.error(format!(
                        "`@throws {{{path}}}` names a type that is not declared in the input, a \
                         `js_sys` error class, or mapped with --external; it is omitted from \
                         `{name}`"
                    ));
                    continue;
                }
            };
            let shape = |d: &TypeDecl<'_>| matches!(d, TypeDecl::Class(c) if c.kind == ClassKind::Interface);
            let base = match &class.lineage[0] {
                Kin::Declared(_, decl) if shape(decl) => {
                    self.warn(format!(
                        "`@throws {{{path}}}` names an interface, which has no runtime class to \
                         test a thrown value against; it is omitted from `{name}`, so its values \
                         land in another variant or `Other`"
                    ));
                    continue;
                }
                // A declared class is named by its Rust path, so `A.Fault`
                // and `B.Fault` stay apart.
                Kin::Declared(loc, _) => {
                    let ns = &loc.path[..loc.path.len() - 1];
                    let module = self.rust_mod(loc.module.as_deref(), ns);
                    let mut base: String = module.iter().map(|m| rustify(Kind::Type, m)).collect();
                    base.push_str(&self.type_ident(loc).to_string());
                    base
                }
                Kin::Named(name) => rustify(Kind::Type, name),
            };
            let numbered = (2..).map(|n| format!("{base}{n}"));
            let mut candidates = std::iter::once(base.clone()).chain(numbered);
            let variant = candidates.find(|c| !used.contains(c)).unwrap_or(base);
            used.push(variant.clone());
            variants.push((variant, ty, class));
        }
        // A class is tested before its ancestors, and one whose ancestry
        // the IR can't see before the built-in ones, as it most likely
        // extends `Error`; otherwise the deeper lineage goes first.
        let opaque = |c: &Thrown<'_>| {
            let name = c.path.rsplit('.').next().unwrap_or_default();
            c.lineage.len() == 2 && self.externals.resolve_type(name).is_some()
        };
        let priority = |i: usize| {
            (
                Reverse(opaque(variants[i].2)),
                Reverse(variants[i].2.lineage.len()),
                i,
            )
        };
        let mut order: Vec<usize> = Vec::new();
        while order.len() < variants.len() {
            let pending = || (0..variants.len()).filter(|i| !order.contains(i));
            let lineage = |i: usize| &variants[i].2.lineage;
            let free = pending().filter(|&i| {
                !pending().any(|j| j != i && lineage(j)[1..].contains(&lineage(i)[0]))
            });
            let next = free.min_by_key(|&i| priority(i));
            let Some(next) = next.or_else(|| pending().min_by_key(|&i| priority(i))) else {
                break;
            };
            order.push(next);
        }
        let name = ident(name);
        let idents: Vec<syn::Ident> = order.iter().map(|&i| ident(&variants[i].0)).collect();
        let payloads: Vec<&TokenStream> = order.iter().map(|&i| &variants[i].1).collect();
        let doc = " Every JS error class named by a `@throws` in these bindings; `Other` is any \
                   other thrown value. `Display` is the error's `message`.";
        quote! {
            #[doc = #doc]
            #[derive(Debug, Clone)]
            pub enum #name {
                #(#idents(#payloads),)*
                Other(JsValue),
            }
            impl From<JsValue> for #name {
                fn from(value: JsValue) -> Self {
                    #(
                        let value = match value.dyn_into::<#payloads>() {
                            Ok(error) => return Self::#idents(error),
                            Err(value) => value,
                        };
                    )*
                    Self::Other(value)
                }
            }
            impl From<#name> for JsValue {
                fn from(error: #name) -> Self {
                    match error {
                        #(#name::#idents(error) => error.into(),)*
                        #name::Other(value) => value,
                    }
                }
            }
            impl AsRef<JsValue> for #name {
                fn as_ref(&self) -> &JsValue {
                    match self {
                        #(Self::#idents(error) => error.as_ref(),)*
                        Self::Other(value) => value,
                    }
                }
            }
            #[wasm_bindgen]
            extern "C" {
                #[wasm_bindgen(js_name = String, catch)]
                fn __ts_gen_js_string(value: &JsValue) -> Result<String, JsValue>;
            }
            impl core::fmt::Display for #name {
                fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
                    let value: &JsValue = self.as_ref();
                    if let Some(error) = value.dyn_ref::<::js_sys::Error>() {
                        return f.write_str(&String::from(error.message()));
                    }
                    if let Some(string) = value.as_string() {
                        return f.write_str(&string);
                    }
                    match __ts_gen_js_string(value) {
                        Ok(string) => f.write_str(&string),
                        Err(_) => write!(f, "{value:?}"),
                    }
                }
            }
            impl std::error::Error for #name {}
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::{rust, GenerateOptions, PromiseReturns};

    const ERRS: &str = "enum RangeErr { @js(instance = RangeError) RangeError(Str); @fallback Error(Str); }
        enum TwoErr { @js(instance = RangeError) RangeError(Str); @js(instance = TypeError) TypeError(Str); @fallback Error(Str); }
        class Fault extends Error {}
        class Sub extends Fault {}
        interface Shape {}
        enum FaultErr { @js(instance = Sub) Sub(Str); @js(instance = Fault) Fault(Str); @fallback Error(Str); }
        enum MixedErr { @js(instance = Fault) Fault(Str); @js(instance = Map) Map(Str); @fallback Error(Str); }
        enum ShapeErr { @js(instance = Shape) Shape(Str); @js(instance = Nowhere) Nowhere(Str); @fallback Error(Str); }";

    fn has(members: &str, options: &GenerateOptions, items: &[&str]) -> String {
        let out = rust(&format!("ir 1;\n{ERRS}\n{members}"), options);
        for item in items {
            assert!(out.contains(item), "no `{item}` in:\n{out}");
        }
        out
    }

    #[test]
    fn a_typed_throw_is_the_error_of_the_catching_binding() {
        has(
            "class A { new() throws RangeErr; go(): str throws RangeErr; get size(): f64 throws RangeErr; get plain(): f64 throws; }",
            &GenerateOptions::new(),
            &[
                "#[wasm_bindgen(constructor, catch)]\n    pub fn new() -> Result<A, RangeError>;",
                "pub fn try_go(this: &A) -> Result<String, RangeError>;",
                "#[wasm_bindgen(method, getter, catch)]\n    pub fn size(this: &A) -> Result<f64, RangeError>;",
                "#[wasm_bindgen(method, getter)]\n    pub fn plain(this: &A) -> f64;",
            ],
        );
    }

    #[test]
    fn a_getter_that_throws_catches_under_fallible() {
        let ir = "class A { get plain(): f64 throws; get safe(): f64; }";
        has(
            ir,
            &GenerateOptions::new().fallible(true),
            &[
                "#[wasm_bindgen(method, getter, catch)]\n    pub fn plain(this: &A) -> Result<f64, JsValue>;",
                "#[wasm_bindgen(method, getter)]\n    pub fn safe(this: &A) -> f64;",
            ],
        );
    }

    #[test]
    fn a_setter_that_throws_catches_as_a_getter_does() {
        let ir = "class A { set typed(value: str) throws RangeErr; set plain(value: f64) throws;
            set safe(value: f64); static set shared(value: f64) throws;
            set held(value: str?!) throws; set bytes(value: buffer) throws; }";
        has(
            ir,
            &GenerateOptions::new(),
            &[
                "#[wasm_bindgen(method, setter, catch)]\n    pub fn set_typed(this: &A, val: &str) -> Result<(), RangeError>;",
                "#[wasm_bindgen(method, setter)]\n    pub fn set_plain(this: &A, val: f64);",
                "pub fn set_shared(val: f64);",
            ],
        );
        let out = has(
            ir,
            &GenerateOptions::new().fallible(true),
            &[
                "#[wasm_bindgen(method, setter, catch)]\n    pub fn set_typed(this: &A, val: &str) -> Result<(), RangeError>;",
                "#[wasm_bindgen(method, setter, catch)]\n    pub fn set_plain(this: &A, val: f64) -> Result<(), JsValue>;",
                "#[wasm_bindgen(method, setter)]\n    pub fn set_safe(this: &A, val: f64);",
                "pub fn set_shared(val: f64) -> Result<(), JsValue>;",
                "pub fn set_held(this: &A, val: Option<&str>) -> Result<(), JsValue>;",
                "fn __set_held_with_null(this: &A, val: &::wasm_bindgen::JsValue) -> Result<(), JsValue>;",
                "pub fn set_held_with_null(&self) -> Result<(), JsValue> {",
                "#[wasm_bindgen(method, setter, catch)]\n    pub fn set_bytes(this: &A, val: &ArrayBuffer) -> Result<(), JsValue>;",
                "#[wasm_bindgen(method, setter, catch, js_name = \"bytes\")]\n    pub fn set_bytes_with_slice(",
            ],
        );
        assert!(
            out.contains("static_method_of = A , setter , catch"),
            "{out}"
        );
        has(
            ir,
            &GenerateOptions::new().fallible(true).errors_as_error(true),
            &["pub fn set_plain(this: &A, val: f64) -> Result<(), ::js_sys::Error>;"],
        );
        has(
            ir,
            &GenerateOptions::new().error_enum("AppError"),
            &[
                "pub fn set_typed(this: &A, val: &str) -> Result<(), AppError>;",
                "RangeError(RangeError),",
            ],
        );
    }

    #[test]
    fn a_catching_getter_states_a_twin_s_name_after_the_catch() {
        has(
            "class A { get bytes(): buffer throws RangeErr; get type(): f64 throws RangeErr; }",
            &GenerateOptions::new(),
            &[
                "#[wasm_bindgen(method, getter, catch, js_name = \"bytes\")]\n    pub fn bytes_js_buffer(this: &A) -> Result<Buffer, RangeError>;",
                "#[wasm_bindgen(method, getter, js_name = \"type\", catch)]\n    pub fn type_(this: &A) -> Result<f64, RangeError>;",
            ],
        );
    }

    #[test]
    fn a_setter_names_the_error_class_it_catches() {
        let ir = |setter: &str| {
            let ir = format!(
                "ir 1;\nenum DomErr {{ @js(instance = DOMException) Dom(Str); @fallback Error(Str); }}\n{setter}"
            );
            let ir = ts_gen_abi::text::parse(&ir).expect("the IR parses");
            let (out, _) = crate::generate_from_ir(ir, None, |_| {}, &GenerateOptions::new())
                .expect("the IR generates");
            out
        };
        let out = ir("class A { set s(value: str) throws DomErr; }");
        let caught = "pub fn set_s(this: &A, val: &str) -> Result<(), DomException>;";
        assert!(out.contains(caught), "{out}");
        assert!(out.contains("use ::web_sys::DomException;"), "{out}");
        // A variable's write catches as a property's does.
        let out = ir("get s(): str;\nset s(value: str) throws DomErr;");
        let caught = "#[wasm_bindgen(setter, catch)]\n    pub fn set_s(val: &str) -> Result<(), DomException>;";
        assert!(out.contains(caught), "{out}");
    }

    #[test]
    fn several_classes_are_their_nearest_common_ancestor() {
        has(
            "two(): str throws TwoErr;\nfaults(): str throws FaultErr;\nmixed(): str throws MixedErr;",
            &GenerateOptions::new(),
            &[
                "pub fn try_two() -> Result<String, Error>;",
                "pub fn try_faults() -> Result<String, Fault>;",
                "pub fn try_mixed() -> Result<String, JsValue>;",
            ],
        );
    }

    #[test]
    fn an_untyped_throw_is_the_default_error() {
        has(
            "go(): str throws;\ntyped(): str throws RangeErr;",
            &GenerateOptions::new().errors_as_error(true),
            &[
                "pub fn try_go() -> Result<String, ::js_sys::Error>;",
                "pub fn try_typed() -> Result<String, RangeError>;",
            ],
        );
    }

    #[test]
    fn only_the_class_a_binding_fails_with_is_imported() {
        let import = "use ::web_sys::DomException;";
        let whole = |throws: &str, member: &str, result: &str| {
            let ir = format!("ir 1;\nenum DomErr {{ {throws} @fallback Rest(Str); }}\n{member}");
            let ir = ts_gen_abi::text::parse(&ir).expect("the IR parses");
            let (out, _) = crate::generate_from_ir(ir, None, |_| {}, &GenerateOptions::new())
                .expect("the IR generates");
            assert!(out.contains(result), "no `{result}` in:\n{out}");
            out
        };
        let dom = "@js(instance = DOMException) Dom(Str);";
        let go = "go(): str throws DomErr;";
        let one = whole(dom, go, "pub fn try_go() -> Result<String, DomException>;");
        assert!(one.contains(import), "{one}");
        // The classes' common ancestor stands for them.
        let two = format!("{dom} @js(instance = TypeError) Type(Str);");
        let two = whole(&two, go, "pub fn try_go() -> Result<String, Error>;");
        assert!(!two.contains(import), "{two}");
        let skipped = whole(dom, "go(x: Vec<u32>): str throws DomErr;", "");
        assert!(!skipped.contains(import), "{skipped}");
        let read = "pub fn v() -> Result<String, DomException>;";
        let variable = whole(dom, "get v(): str throws DomErr;", read);
        assert!(variable.contains(import), "{variable}");
    }

    #[test]
    fn a_typed_rejection_types_the_promise() {
        has(
            "load(): future<str, RangeErr>;\nsafe(): future<str, never>;\nboth(): future<str, RangeErr> throws RangeErr;",
            &GenerateOptions::new(),
            &[
                "pub async fn load() -> Result<String, RangeError>;",
                "pub fn load_promise() -> Promise<JsString, RangeError>;",
                "pub async fn safe() -> String;",
                "pub fn safe_promise() -> Promise<JsString>;",
            ],
        );
        let fallible = GenerateOptions::new().fallible(true);
        has(
            "load(): future<str, RangeErr>;\nboth(): future<str, RangeErr> throws RangeErr;",
            &fallible,
            &[
                "#[wasm_bindgen(catch, js_name = \"load\")]\n    pub fn load_promise() -> Promise<JsString, RangeError>;",
                "pub fn both_promise() -> Result<Promise<JsString, RangeError>, RangeError>;",
            ],
        );
    }

    #[test]
    fn what_never_returns_is_only_caught() {
        let out = has(
            "fail(): never throws;\nlater(): future<never>;",
            &GenerateOptions::new(),
            &[
                "#[wasm_bindgen(catch)]\n    pub fn fail() -> Result<(), JsValue>;",
                "pub async fn later() -> Result<(), JsValue>;",
                "pub fn later_promise() -> Promise<Undefined>;",
            ],
        );
        assert!(!out.contains("try_fail"), "{out}");
    }

    #[test]
    fn a_promise_is_bound_as_the_mode_says() {
        let members =
            "load(): future<str, RangeErr>;\ndone(): future<unit>;\nsafe(): future<str, never>;";
        let promise = GenerateOptions::new().promise_returns(PromiseReturns::Promise);
        let out = has(
            members,
            &promise,
            &[
                "#[wasm_bindgen(catch)]\n    pub fn load() -> Promise<String, RangeError>;",
                "#[wasm_bindgen(catch)]\n    pub fn done() -> Promise<Undefined>;",
                "extern \"C\" {\n    pub fn safe() -> Promise<String>;",
            ],
        );
        assert!(!out.contains("async") && !out.contains("_promise"), "{out}");
        let only = GenerateOptions::new().promise_returns(PromiseReturns::Async);
        let out = has(
            members,
            &only,
            &["pub async fn load() -> Result<String, RangeError>;"],
        );
        assert!(!out.contains("_promise"), "{out}");
    }

    #[test]
    fn to_string_is_display() {
        let out = has(
            "class S { toString(): str throws; toString(radix: f64): str throws; }\nclass P<T> { toString(): str; }",
            &GenerateOptions::new(),
            &[
                "pub fn try_to_string(this: &S) -> Result<String, JsValue>;",
                "impl core::fmt::Display for S {",
                "f.write_str(&self.try_to_string().map_err(|_| core::fmt::Error)?)",
                "pub fn to_string_with_radix(this: &S, radix: f64) -> String;",
                "#[wasm_bindgen(method, catch, js_name = \"toString\")]\n    fn __to_string<T: ::wasm_bindgen::JsGeneric>(this: &P<T>) -> Result<String, JsValue>;",
                "impl<T: ::wasm_bindgen::JsGeneric> core::fmt::Display for P<T> {",
                "f.write_str(&self.__to_string().map_err(|_| core::fmt::Error)?)",
            ],
        );
        assert!(!out.contains("pub fn to_string("), "{out}");
    }

    #[test]
    fn the_error_enum_tests_a_class_before_its_ancestors() {
        let ir = format!("ir 1;\n{ERRS}\na(): str throws RangeErr;\nb(): str throws FaultErr;\nc(): str throws ShapeErr;\nd(): str throws;");
        let ir = ts_gen_abi::text::parse(&ir).expect("the IR parses");
        let options = GenerateOptions::new().error_enum("AppError");
        let (out, diagnostics) = crate::generate_from_ir(ir, None, |_| {}, &options).unwrap();
        for item in [
            "pub fn try_a() -> Result<String, AppError>;",
            "pub fn try_d() -> Result<String, JsValue>;",
            "pub enum AppError {\n    Sub(Sub),\n    RangeError(RangeError),\n    Fault(Fault),\n    TypeError(TypeError),\n    Error(Error),\n    Other(JsValue),\n}",
            "impl From<JsValue> for AppError {",
            "let value = match value.dyn_into::<Sub>() {\n            Ok(error) => return Self::Sub(error),",
            "impl std::error::Error for AppError {}",
        ] {
            assert!(out.contains(item), "no `{item}` in:\n{out}");
        }
        assert!(diagnostics
            .warnings
            .iter()
            .any(|w| w.contains("`@throws {Shape}` names an interface")));
        assert!(diagnostics
            .errors
            .iter()
            .any(|e| e.contains("`@throws {Nowhere}` names a type that is not declared")));
    }

    #[test]
    fn a_getter_of_a_promise_fails_with_what_the_read_throws() {
        has(
            "class C { get p(): future<str> throws RangeErr; get q(): future<str, RangeErr>; }",
            &GenerateOptions::new(),
            &[
                "#[wasm_bindgen(method, getter, catch)]\n    pub fn p(this: &C) -> Result<Promise<JsString>, RangeError>;",
                "#[wasm_bindgen(method, getter)]\n    pub fn q(this: &C) -> Promise<JsString>;",
            ],
        );
    }

    #[test]
    fn classes_with_no_error_in_common_are_any_value_with_a_warning() {
        let ir = format!("ir 1;\n{ERRS}\na(): str throws MixedErr;\nb(): future<str, MixedErr>;\nc(): str throws TwoErr;");
        let ir = ts_gen_abi::text::parse(&ir).expect("the IR parses");
        let options = GenerateOptions::new();
        let (out, diagnostics) = crate::generate_from_ir(ir, None, |_| {}, &options).unwrap();
        assert!(
            out.contains("pub fn try_a() -> Result<String, JsValue>;"),
            "{out}"
        );
        let erased = "union `Fault | Map` has no common supertype, erased to JsValue";
        assert_eq!(diagnostics.warnings, [erased]);
    }

    #[test]
    fn a_class_no_crate_declares_is_an_error_only_where_a_binding_names_it() {
        let errors = |members: &str| {
            let ir = format!(
                "ir 1;\nenum DomErr {{ @js(instance = DOMException) Dom(Str); @fallback Rest(Str); }}
                enum TwoErr {{ @js(instance = DOMException) Dom(Str); @js(instance = TypeError) Type(Str); @fallback Rest(Str); }}
                enum LostErr {{ @js(instance = DOMException) Dom(Str); @js(instance = Nowhere) Nowhere(Str); @fallback Rest(Str); }}
                {members}"
            );
            let ir = ts_gen_abi::text::parse(&ir).expect("the IR parses");
            let options = GenerateOptions::new();
            let no_web_sys =
                |externals: &mut crate::externals::ExternalMap| externals.clear_defaults();
            let (out, diagnostics) =
                crate::generate_from_ir(ir, None, no_web_sys, &options).unwrap();
            (out, diagnostics.errors)
        };
        let builtin =
            "builtin type `DOMException` is not in `js_sys` and has no external mapping. \
                       Use --external to map this type.";
        let (out, said) = errors("a(): str throws DomErr;\nb(): future<str, DomErr>;");
        assert!(out.contains("use JsValue as DomException;"), "{out}");
        assert_eq!(said, [builtin]);
        // The ancestor that stands for several classes names none of them.
        let two = "a(): str throws TwoErr;\nb(): future<str, DomErr> throws TwoErr;";
        let (out, said) = errors(&format!("{two}\nc(): str throws LostErr;"));
        assert!(
            !out.contains("DomException") && !out.contains("Nowhere"),
            "{out}"
        );
        assert_eq!(said, [""; 0]);
        // A member with no binding names nothing.
        let (out, said) = errors("a(): Unit throws DomErr;");
        assert!(!out.contains("DomException"), "{out}");
        assert_eq!(said, [""; 0]);
    }

    #[test]
    fn untyped_throws_alone_add_no_class_to_the_error_enum() {
        let out = has(
            "enum AnyErr extends err {}\na(): str throws;\nb(): future<str>;\nc(): str throws AnyErr;",
            &GenerateOptions::new().error_enum("AppError"),
            &["pub enum AppError {\n    Other(JsValue),\n}"],
        );
        assert!(!out.contains("dyn_into"), "{out}");
    }

    #[test]
    fn the_error_enum_has_classes_where_a_member_of_the_output_names_one() {
        let variants = |members: &str, classes: &str| {
            let named =
                "enum SyntaxErr { @js(instance = SyntaxError) Syntax(Str); @fallback Rest(Str); }";
            has(
                &format!("{named}\n{members}"),
                &GenerateOptions::new().error_enum("AppError"),
                &[&format!(
                    "pub enum AppError {{\n{classes}    Other(JsValue),\n}}"
                )],
            );
        };
        let classes = "    SyntaxError(SyntaxError),\n    Error(Error),\n";
        // A member with no binding names its class all the same.
        variants("f(x: Vec<u32>): f64 throws SyntaxErr;", classes);
        variants("f(): future<f64, SyntaxErr>;", classes);
        variants("class K { get s(): f64 throws SyntaxErr; }", classes);
        variants("get s(): f64 throws SyntaxErr;", classes);
        variants("class K { set s(v: f64) throws SyntaxErr; }", classes);
        variants("set s(v: f64) throws SyntaxErr;", classes);
    }

    #[test]
    fn an_error_enum_named_like_a_type_is_an_error() {
        let ir = ts_gen_abi::text::parse("ir 1;\nclass Fault {}").expect("the IR parses");
        let options = GenerateOptions::new().error_enum("Fault");
        let (_, diagnostics) = crate::generate_from_ir(ir, None, |_| {}, &options).unwrap();
        let collides =
            "--error-enum name `Fault` collides with a declared type; pass a different name";
        assert_eq!(diagnostics.errors, [collides]);
    }
}
