//! Rust names for the IR's declarations: where a declaration is emitted,
//! what it is called there, and the path that names it from elsewhere.

use proc_macro2::{TokenStream, TokenTree};
use quote::{format_ident, quote, ToTokens};
use std::collections::{BTreeMap, HashSet};

use ts_gen_abi::ir::{Class, Decl, Ir, Path};
use ts_gen_abi::resolve::{Context, Location, TypeDecl};
use ts_gen_abi::surface::Root;

use crate::externals::{ExternalMap, JS_SYS_RESERVED, WEB_SYS_DEFAULTS};
use crate::naming::{self, rustify, Kind};
use crate::scopes::Value;
use crate::Gen;

/// Prelude names the generated code spells bare, Rust's and the two of
/// wasm-bindgen's, so a declaration named like one is moved aside as a
/// `js_sys` collision is. Re-exporting it under its own name would shadow
/// the prelude again.
const RUST_PRELUDE_RESERVED: &[&str] = &[
    "AsMut",
    "AsRef",
    "Box",
    "Clone",
    "Copy",
    "Default",
    "DoubleEndedIterator",
    "Drop",
    "Eq",
    "Err",
    "ExactSizeIterator",
    "Extend",
    "Fn",
    "FnMut",
    "FnOnce",
    "From",
    "FromIterator",
    "Into",
    "IntoIterator",
    "JsCast",
    "JsValue",
    "None",
    "Ok",
    "Option",
    "Ord",
    "PartialEq",
    "PartialOrd",
    "Result",
    "Send",
    "Sized",
    "Some",
    "String",
    "Sync",
    "ToOwned",
    "ToString",
    "TryFrom",
    "TryInto",
    "Unpin",
    "Vec",
];

/// A place in the IR: a `module` block, or the globals, and the
/// namespaces inside it.
#[derive(Clone, Debug, Default)]
pub(crate) struct At<'a> {
    pub module: Option<&'a str>,
    pub ns: Vec<&'a str>,
}

impl<'a> At<'a> {
    /// Where a path written here resolves.
    pub fn cx(&self) -> Context<'a> {
        Context {
            module: self.module,
            namespace: self.ns.clone(),
            ..Context::default()
        }
    }

    /// The location of the declaration `name` here.
    pub fn loc(&self, name: &str) -> Location {
        let mut path: Vec<String> = self.ns.iter().map(|s| s.to_string()).collect();
        path.push(name.to_string());
        Location {
            module: self.module.map(Into::into),
            path,
        }
    }

    pub fn inside(&self, ns: &'a str) -> At<'a> {
        let mut at = self.clone();
        at.ns.push(ns);
        at
    }
}

/// A Rust identifier for `name`: invalid characters dropped, a leading
/// digit prefixed, a keyword raw or, where it can't be, suffixed. A name
/// that is a number, as an arm of a number literal has, keeps its sign
/// and its point: `-1` is `_Neg1` and `0.5` `_0_5`.
pub(crate) fn ident(name: &str) -> syn::Ident {
    let number = ts_gen_abi::text::is_number(name);
    let spelled = match number {
        true => name.replace('-', "Neg").replace('.', "_"),
        false => name.to_string(),
    };
    let kept: String = spelled
        .chars()
        .filter(|c| c.is_alphanumeric() || *c == '_')
        .collect();
    let kept = if !kept.chars().any(char::is_alphanumeric) {
        match naming::symbol_words(name) {
            Some(_) => rustify(Kind::Type, name),
            None => "__unknown__".to_string(),
        }
    } else if number || kept.starts_with(|c: char| c.is_ascii_digit()) {
        format!("_{kept}")
    } else {
        kept
    };
    if let Ok(ident) = syn::parse_str::<syn::Ident>(&kept) {
        return ident;
    }
    match kept.as_str() {
        "self" | "Self" | "super" | "crate" => format_ident!("{kept}_"),
        _ => syn::Ident::new_raw(&kept, proc_macro2::Span::call_site()),
    }
}

/// The identifier of the IR's `name` as a `kind`.
pub(crate) fn cased(kind: Kind, name: &str) -> syn::Ident {
    ident(&rustify(kind, name))
}

/// The name of a function, method or accessor: a keyword takes a trailing
/// underscore.
pub(crate) fn fn_ident(name: &str) -> syn::Ident {
    let id = ident(name);
    match id.to_string().strip_prefix("r#") {
        Some(bare) => format_ident!("{bare}_"),
        None => id,
    }
}

/// Whether a binding named `ident` needs `js_name` to bind `js`.
pub(crate) fn needs_js_name(ident: &syn::Ident, js: &str) -> bool {
    use syn::ext::IdentExt;
    ident.unraw() != js
}

/// `js_namespace = "A"`, or `js_namespace = ["A", "B"]`.
pub(crate) fn js_namespace_attr(ns: &[String]) -> Option<TokenStream> {
    match ns {
        [] => None,
        [one] => Some(quote! { js_namespace = #one }),
        many => Some(quote! { js_namespace = [#(#many),*] }),
    }
}

/// Whether the output spells `name` bare as another crate's: a type of
/// the `js_sys` glob import or a name of a prelude.
pub(crate) fn reserved(name: &str) -> bool {
    JS_SYS_RESERVED.contains(&name) || RUST_PRELUDE_RESERVED.contains(&name)
}

/// The name a type declared as `name` is read by from outside its
/// bindings: its own, which one moved aside is re-exported under, unless
/// it is a prelude's, which is not re-exported.
fn public(name: &str) -> String {
    match RUST_PRELUDE_RESERVED.contains(&name) {
        true => format!("{name}_"),
        false => name.to_string(),
    }
}

/// The identifier of a type named `name`: one named like something the
/// output spells bare is moved aside.
fn aside(name: &str) -> syn::Ident {
    match reserved(name) {
        true => format_ident!("{name}_"),
        false => ident(name),
    }
}

/// The `module` blocks of `ir` that `externals` covers whole, every
/// declaration of theirs mapped, and a warning for each of `roots` it
/// covers only in part.
pub(crate) fn externalised(
    ir: &Ir,
    externals: &ExternalMap,
    roots: &[Root],
) -> (HashSet<String>, Vec<String>) {
    let mut modules: BTreeMap<&str, Vec<String>> = BTreeMap::new();
    for d in &ir.items {
        let Decl::Module(m) = d else { continue };
        let names = modules.entry(&m.spec).or_default();
        for d in &m.items {
            // A function, variable or constant is known by its Rust name,
            // once for its overloads and its setter.
            let name = match d {
                Decl::Member(m) => m.kind.name().map(|n| rustify(Value::of(m).kind(), n)),
                d => d.name().map(Into::into),
            };
            let repeated = |n: &String| matches!(d, Decl::Member(_)) && names.contains(n);
            names.extend(name.filter(|n| !repeated(n)));
        }
    }
    let (mut whole, mut partial) = (HashSet::new(), Vec::new());
    for (spec, names) in modules {
        let unmapped = |n: &&String| externals.resolve(n, n, spec).is_none();
        let unresolved: Vec<&str> = names.iter().filter(unmapped).map(|n| n.as_str()).collect();
        if unresolved.is_empty() {
            whole.insert(spec.to_string());
        } else if unresolved.len() < names.len() && roots.contains(&Root::Module(spec.into())) {
            partial.push(format!(
                "module \"{spec}\" partially externalised; emitting bindings for unresolved \
                 types: {}",
                unresolved.join(", ")
            ));
        }
    }
    (whole, partial)
}

impl<'a> Gen<'a> {
    /// The Rust module the declarations of `module` and `ns` are emitted
    /// in.
    pub(crate) fn rust_mod(&self, module: Option<&str>, ns: &[String]) -> Vec<String> {
        self.names.rust_mod(self, module, ns)
    }

    pub(crate) fn rust_mod_at(&self, at: &At<'_>) -> Vec<String> {
        let ns: Vec<String> = at.ns.iter().map(|s| s.to_string()).collect();
        self.rust_mod(at.module, &ns)
    }

    /// The JS namespace of what `at` declares.
    pub(crate) fn js_namespace(&self, at: &At<'_>) -> Vec<String> {
        self.names.js_namespace(self, at)
    }

    /// The JS name of the declaration at `loc`: the one its module
    /// exports it under, else its own.
    pub(crate) fn js_name(&self, loc: &Location) -> String {
        if let Some(exported) = self.names.js(loc) {
            return exported.clone();
        }
        let js = self.symbols.js_path(loc.module.as_deref(), &loc.path);
        js.last().cloned().unwrap_or_default()
    }

    /// The name the type at `loc` is declared under, before one the
    /// output spells bare is moved aside: what names its builder.
    pub(crate) fn type_name(&self, loc: &Location) -> String {
        self.names.ty(loc)
    }

    /// The identifier the type at `loc` is declared under. One named like
    /// something the output spells bare is moved aside.
    pub(crate) fn type_ident(&self, loc: &Location) -> syn::Ident {
        aside(&self.type_name(loc))
    }

    /// Whether the type at `loc` is re-exported under its own name beside
    /// its moved-aside identifier.
    pub(crate) fn reexported(&self, loc: &Location) -> Option<syn::Ident> {
        let name = self.type_name(loc);
        (JS_SYS_RESERVED.contains(&name.as_str())
            && !RUST_PRELUDE_RESERVED.contains(&name.as_str()))
        .then(|| ident(&name))
    }

    /// The Rust type another crate declares for the declaration at `loc`:
    /// a `js_sys` type in scope by the glob import, an `--external`
    /// mapping or a web platform default. Beside it the path a `use`
    /// brings it in by, under its JS name as a type's is cased; a
    /// qualified name's last segment may be a local type's, so its path
    /// is spelled in place.
    pub(crate) fn external_of(&self, loc: &Location) -> Option<(TokenStream, Option<String>)> {
        let bare = |name: &str| {
            let id = ident(name);
            quote! { #id }
        };
        // The name its own bindings declare it under, and the one they
        // have it by from outside, which a mapping of its module or
        // namespace names it by.
        let rust = self.names.ty(loc);
        let public = public(&rust);
        // A path to a type the `js_sys` glob import brings in names it
        // bare, and any other is used as that name.
        let used = |path: String| {
            let glob = path.strip_prefix("::js_sys::");
            match glob.filter(|rust| JS_SYS_RESERVED.contains(rust)) {
                Some(rust) => (bare(rust), None),
                None => (aside(&rust).to_token_stream(), Some(path)),
            }
        };
        match (&loc.module, loc.path.as_slice()) {
            (None, [name]) if JS_SYS_RESERVED.contains(&name.as_str()) => Some((bare(name), None)),
            (None, [name]) => Some(used(self.externals.resolve_type(name)?.path)),
            (Some(m), [ns @ .., name]) if ns.is_empty() || self.externalised.contains(m) => {
                // In a namespace it is in that namespace's module.
                let own = self.rust_mod(Some(m), &[]).len();
                let mods = self.rust_mod(Some(m), ns);
                let mods = mods[own..].iter().map(|ns| format!("{ns}::"));
                let within: String = mods.chain([public]).collect();
                Some(used(self.externals.resolve(name, &within, m)?.path))
            }
            (None, _) => {
                let path = self
                    .externals
                    .resolve_qualified(&loc.path.join("."), &public)?;
                Some((path.path.parse().ok()?, None))
            }
            (Some(_), _) => None,
        }
    }

    /// Whether a mapping of its module or of its namespace covers the
    /// type at `loc`, which give a type the name its own bindings number
    /// it to. A mapping of the type itself gives it another path, and
    /// leaves it its name there, which the others are numbered past.
    pub(crate) fn named_by_mapping(&self, loc: &Location) -> bool {
        match (&loc.module, loc.path.as_slice()) {
            (Some(m), [ns @ .., _]) if ns.is_empty() || self.externalised.contains(m) => {
                self.externals.names_in_module(m)
            }
            (None, [_, _, ..]) => self.externals.names_in_namespace(&loc.path.join(".")),
            _ => false,
        }
    }

    /// [`Gen::external_of`] `loc`, as a use of it.
    pub(crate) fn external(&self, loc: &Location) -> Option<TokenStream> {
        let (tokens, used) = self.external_of(loc)?;
        Some(match used {
            Some(path) => self.used_as(&tokens.to_string(), path).to_token_stream(),
            None => tokens,
        })
    }

    /// The name a `use` brings the Rust path `path` in under: `name`,
    /// numbered where a type the output declares or the `use` of another
    /// path has it.
    fn used_as(&self, name: &str, path: String) -> syn::Ident {
        let mut uses = self.uses.borrow_mut();
        let numbered = (2..).map(|n| format!("{name}{n}"));
        let mut names = std::iter::once(name.to_string()).chain(numbered);
        let free = |name: &String| match uses.get(name) {
            Some(used) => *used == path,
            None => !self.unions.borrow().declares(name),
        };
        let name = names.find(free).unwrap_or_default();
        let id = ident(&name);
        uses.insert(name, path);
        id
    }

    /// [`Gen::external_of`] `loc` by its full path as `at` reads it,
    /// which names the type whatever is declared there under its name,
    /// and brings in no `use`.
    pub(crate) fn external_path(&self, loc: &Location, at: &At<'_>) -> Option<TokenStream> {
        let (tokens, used) = self.external_of(loc)?;
        match (used, &loc.module, loc.path.as_slice()) {
            (Some(path), ..) => Some(self.root_relative(path.parse().ok()?, at)),
            (None, None, [_]) => Some(quote! { ::js_sys::#tokens }),
            (None, ..) => Some(self.root_relative(tokens, at)),
        }
    }

    /// The path `path` an external is mapped to, as `at` reads it. One
    /// that starts at `super` or `self` is relative to the root of the
    /// output, where a `use` of it is written, so a module below the
    /// root goes up to it first.
    pub(crate) fn root_relative(&self, path: TokenStream, at: &At<'_>) -> TokenStream {
        let below = self.rust_mod_at(at).len();
        let mut rest = path.clone().into_iter().peekable();
        let lead = match rest.peek() {
            Some(TokenTree::Ident(lead)) if below > 0 => lead.to_string(),
            _ => return path,
        };
        match lead.as_str() {
            "super" => {}
            // `self`, and the `::` after it.
            "self" => drop(rest.nth(2)),
            _ => return path,
        }
        let ups = (0..below).map(|_| quote! { super:: });
        quote! { #(#ups)* #(#rest)* }
    }

    /// The class `path`, declared nowhere: what another crate declares
    /// for the name.
    pub(crate) fn undeclared(&self, path: &Path) -> TokenStream {
        let loc = Location {
            module: None,
            path: path.segments.clone(),
        };
        let external = self.external(&loc);
        external.unwrap_or_else(|| self.unresolved(&path.segments))
    }

    /// `JsValue` under the name of a type no crate declares, which keeps
    /// the output building. A web platform type is one `--no-web-sys`
    /// left without its crate.
    fn unresolved(&self, path: &[String]) -> TokenStream {
        let dotted = path.join(".");
        let web = |name: &String| WEB_SYS_DEFAULTS.iter().any(|(web, _)| web == name);
        self.error(match path {
            [name] if web(name) => format!(
                "builtin type `{name}` is not in `js_sys` and has no external mapping. Use \
                 --external to map this type."
            ),
            _ => format!("Unresolved type `{dotted}`. Use --external to map this type."),
        });
        match path {
            [name] => {
                let name = aside(&rustify(Kind::Type, name)).to_string();
                self.used_as(&name, "JsValue".into()).to_token_stream()
            }
            _ => quote! { JsValue },
        }
    }

    /// Whether `ty` is `JsValue`, by that name or the name of a type no
    /// crate declares.
    pub(crate) fn is_unresolved(&self, ty: &TokenStream) -> bool {
        let name = ty.to_string();
        name == "JsValue"
            || self
                .uses
                .borrow()
                .get(&name)
                .is_some_and(|u| u == "JsValue")
    }

    /// The `use` of each external type the output names bare.
    pub(crate) fn external_uses(&self) -> TokenStream {
        let uses = self.uses.borrow();
        let uses = uses.iter().map(|(name, path)| {
            let name = ident(name);
            let path: TokenStream = path.parse().unwrap_or(quote! { JsValue });
            quote! { #[allow(dead_code)] use #path as #name; }
        });
        quote! { #(#uses)* }
    }

    /// Whether the type at `loc` is mapped by `--external` to a generic
    /// Rust type (`Fetcher<T>=…`, `Intl.Foo<T>=…`). Read as
    /// [`Gen::external_of`] resolves it: a global or a module's type by
    /// its name, one in a global namespace by its qualified path.
    pub(crate) fn generic_external(&self, loc: &Location) -> bool {
        match (&loc.module, loc.path.as_slice()) {
            (None, [name]) => self.externals.is_generic(name),
            (Some(m), [ns @ .., name]) if ns.is_empty() || self.externalised.contains(m) => {
                self.externals.is_generic(name)
            }
            (None, path) => self.externals.is_generic(&path.join(".")),
            (Some(_), _) => false,
        }
    }

    /// Whether the IR's own declaration `d` stands for a type another
    /// crate declares: a memberless class the external map or `js_sys`
    /// knows by name.
    pub(crate) fn stands_for_external(&self, c: &Class, loc: &Location) -> bool {
        let bare = c.members.is_empty() && c.extends.is_empty() && c.implements.is_empty();
        bare && self.external_of(loc).is_some()
    }

    /// The path that names the type at `loc` from `at`. `lib` is the lib
    /// that declares it, for one the IR doesn't. Among the type
    /// parameters of `cx` a bare name is one of theirs, so a type named
    /// like one is named from its module.
    pub(crate) fn type_path(
        &self,
        loc: &Location,
        decl: TypeDecl<'_>,
        lib: Option<usize>,
        cx: &Context<'_>,
        at: &At<'_>,
    ) -> Result<TokenStream, String> {
        let path = self.path_from(loc, decl, lib, at)?;
        let written = path.to_string();
        Ok(
            match cx
                .tparams
                .iter()
                .any(|name| cased(Kind::Type, name) == written)
            {
                true => quote! { self::#path },
                false => path,
            },
        )
    }

    fn path_from(
        &self,
        loc: &Location,
        decl: TypeDecl<'_>,
        lib: Option<usize>,
        at: &At<'_>,
    ) -> Result<TokenStream, String> {
        let stub = matches!(decl, TypeDecl::Class(c) if self.stands_for_external(c, loc));
        let mapped = loc
            .module
            .as_ref()
            .is_some_and(|m| self.externalised.contains(m));
        if lib.is_some() || stub || mapped {
            let external = self.external(loc);
            return Ok(match (external, lib, decl) {
                (Some(external), ..) => external,
                // `js_sys` declares none of a lib's enums.
                (None, Some(lib), TypeDecl::Enum(_)) => self.lib_enum(loc, lib),
                (None, ..) => self.unresolved(&loc.path),
            });
        }
        let ns = &loc.path[..loc.path.len() - 1];
        let to = self.rust_mod(loc.module.as_deref(), ns);
        let from = self.rust_mod_at(at);
        let id = self.type_ident(loc);
        if to == from {
            return Ok(quote! { #id });
        }
        let common = to.iter().zip(&from).take_while(|(a, b)| a == b).count();
        let ups = (common..from.len()).map(|_| quote! { super:: });
        let downs = to[common..].iter().map(|s| ident(s));
        Ok(quote! { #(#ups)* #(#downs ::)* #id })
    }
}

#[cfg(test)]
mod tests {
    use crate::GenerateOptions;

    /// Only a number as the IR writes one is spelt as a number.
    #[test]
    fn a_name_is_a_number_only_as_the_ir_writes_one() {
        let spelt = |name: &str| super::ident(name).to_string();
        assert_eq!(["-1", "0.5", "200"].map(spelt), ["_Neg1", "_0_5", "_200"]);
        assert_eq!(
            ["+1", ".5", "1.", "01", "-"].map(spelt),
            ["_1", "_5", "_1", "_01", "Minus"]
        );
    }

    #[test]
    fn a_mapped_modules_type_is_the_name_its_module_declares_it_under() {
        let ir = "ir 1;\nmodule \"node:url\" { class URL { go(); } class Url { go(); } class DOMThing { go(); } namespace NS { class HTMLInner { go(); } } export { URL, Url, DOMThing, NS }; }\nmodule \"x:foo-bar/v2\" { class XMLThing { go(); } export { XMLThing }; }\nmodule \"app\" { take(u: \"node:url\".URL, v: \"node:url\".Url, d: \"node:url\".DOMThing, x: \"x:foo-bar/v2\".XMLThing, n: \"node:url\".NS.HTMLInner, i: Geo.HTMLPoint, j: Geo.Inner.DOMPoint); export { take }; }\nnamespace Geo { class HTMLPoint {} namespace Inner { class DOMPoint {} } }";
        let ir = ts_gen_abi::text::parse(ir).expect("the IR parses");
        let roots = vec![crate::Root::Module("app".into())];
        let options = GenerateOptions::new().roots(roots);
        let external = "node:*=::node_sys::*,x:*=::x_sys::*,Geo.*=::geo::*";
        let made = crate::generate_from_ir(ir, None, |map| map.add_mappings(external), &options);
        let (out, diagnostics) = made.expect("the IR generates");
        let none = diagnostics.errors.is_empty() && diagnostics.warnings.is_empty();
        assert!(none, "{:?} {:?}", diagnostics.errors, diagnostics.warnings);
        for item in [
            "use ::node_sys::url::DomThing;",
            "use ::node_sys::url::Url;",
            "use ::node_sys::url::Url2;",
            "use ::x_sys::foo_bar::v2::XmlThing;",
            "use ::node_sys::url::ns::HtmlInner;",
            "n: &HtmlInner,",
            "u: &Url2,",
            "v: &Url,",
            "d: &DomThing,",
            "x: &XmlThing,",
            "i: &::geo::HtmlPoint,",
            "j: &::geo::inner::DomPoint,",
        ] {
            assert!(out.contains(item), "no `{item}` in:\n{out}");
        }
    }

    /// What `--export app` under `external` generates of `ir`.
    fn consumer(ir: &str, external: &str) -> String {
        let ir = ts_gen_abi::text::parse(ir).expect("the IR parses");
        let options = GenerateOptions::new().roots(vec![crate::Root::Module("app".into())]);
        let made = crate::generate_from_ir(ir, None, |map| map.add_mappings(external), &options);
        made.expect("the IR generates").0
    }

    #[test]
    fn a_mapped_modules_type_is_named_as_its_export_list_names_it() {
        // The exported `URL` keeps the name from the local `Url`, and a
        // namespace is the module of the name it is exported under.
        let ir = "ir 1;\nmodule \"node:url\" {\n  class URL { go(): Url; }\n  interface Url { get x(): f64; }\n  namespace NS { class HTMLInner { go(); } }\n  namespace DOMNs { class A { go(); } }\n  namespace Loc { interface B { get x(): f64; } }\n  class C { b(): Loc.B; }\n  export { URL, NS as Geo, DOMNs, C };\n}\nmodule \"app\" { take(u: \"node:url\".URL, n: \"node:url\".NS.HTMLInner, a: \"node:url\".DOMNs.A, b: \"node:url\".Loc.B); export { take }; }";
        let out = consumer(ir, "node:*=::node_sys::*");
        for item in [
            "use ::node_sys::url::Url;",
            "use ::node_sys::url::geo::HtmlInner;",
            "use ::node_sys::url::dom_ns::A;",
            "use ::node_sys::url::loc::B;",
            "pub fn take(u: &Url, n: &HtmlInner, a: &A, b: &B);",
        ] {
            assert!(out.contains(item), "no `{item}` in:\n{out}");
        }
    }

    #[test]
    fn stubs_a_namespace_mapping_names_are_numbered_as_its_bindings_number_them() {
        let ir = "ir 1;\nnamespace Geo { class HTMLPoint {} class HtmlPoint {} }\nmodule \"x:geo\" { class HTMLPoint {} class HtmlPoint {} export { HTMLPoint, HtmlPoint }; }\nmodule \"app\" { take(a: Geo.HTMLPoint, b: Geo.HtmlPoint, c: \"x:geo\".HTMLPoint, d: \"x:geo\".HtmlPoint); export { take }; }";
        let out = consumer(ir, "Geo.*=::geo::*,x:geo=::x_geo");
        for item in [
            "use ::x_geo::HtmlPoint2;",
            "use ::x_geo::HtmlPoint;",
            "pub fn take(a: &::geo::HtmlPoint2, b: &::geo::HtmlPoint, c: &HtmlPoint2, d: &HtmlPoint);",
        ] {
            assert!(out.contains(item), "no `{item}` in:\n{out}");
        }
    }

    /// The names the bindings of `root` in `ir`, generated with no
    /// mapping, declare its types under, in the IR's order.
    fn provided(ir: &str, root: Option<&str>) -> Vec<String> {
        let (out, _) = generate(ir, "", root.as_slice());
        let types = out.split("pub type ").skip(1);
        types
            .map(|t| t.split_once(';').unwrap().0.to_string())
            .collect()
    }

    #[test]
    fn a_stub_mapped_by_its_own_name_claims_its_name_in_its_module() {
        let ir = "ir 1;\nmodule \"node:url\" { class XMLDoc {} class XmlDoc {} export { XMLDoc, XmlDoc }; }\nmodule \"app\" { take(u: \"node:url\".XMLDoc, v: \"node:url\".XmlDoc); export { take }; }";
        let provided = provided(ir, Some("node:url"));
        assert_eq!(provided, ["XmlDoc2", "XmlDoc"]);
        let used = |name: &String| format!("use ::node_sys::url::{name};");
        let (upper, lower) = (used(&provided[0]), used(&provided[1]));
        // The module's mapping alone names both as the module does.
        let out = consumer(ir, "node:*=::node_sys::*");
        for item in [&upper, &lower, "pub fn take(u: &XmlDoc2, v: &XmlDoc);"] {
            assert!(out.contains(item), "no `{item}` in:\n{out}");
        }
        // A mapping of one gives it another path, and the other the
        // name the module declares it under still.
        let out = consumer(ir, "XmlDoc=::legacy::Doc,node:*=::node_sys::*");
        for item in [
            &upper,
            "use ::legacy::Doc as XmlDoc;",
            "pub fn take(u: &XmlDoc2, v: &XmlDoc);",
        ] {
            assert!(out.contains(item), "no `{item}` in:\n{out}");
        }
        assert!(!out.contains(&lower), "{out}");
        let out = consumer(ir, "XMLDoc=::legacy::Doc,node:*=::node_sys::*");
        for item in [
            &lower,
            "use ::legacy::Doc as XmlDoc2;",
            "pub fn take(u: &XmlDoc2, v: &XmlDoc);",
        ] {
            assert!(out.contains(item), "no `{item}` in:\n{out}");
        }
        assert!(!out.contains(&upper), "{out}");
    }

    #[test]
    fn a_stub_mapped_by_its_own_path_claims_its_name_in_its_namespace() {
        let ir = "ir 1;\nnamespace Geo { class HTMLPoint {} class HtmlPoint {} }\nmodule \"app\" { take(a: Geo.HTMLPoint, b: Geo.HtmlPoint); export { take }; }";
        let provided = provided(ir, None);
        assert_eq!(provided, ["HtmlPoint2", "HtmlPoint"]);
        let named = |name: &String| format!("&::geo::{name}");
        let (upper, lower) = (named(&provided[0]), named(&provided[1]));
        let takes = |out: &str, a: &str, b: &str| {
            let take = format!("pub fn take(a: {a}, b: {b});");
            assert!(out.contains(&take), "no `{take}` in:\n{out}");
        };
        takes(&consumer(ir, "Geo.*=::geo::*"), &upper, &lower);
        let one = "Geo.HtmlPoint=::legacy::Point,Geo.*=::geo::*";
        takes(&consumer(ir, one), &upper, "&::legacy::Point");
        let other = "Geo.HTMLPoint=::legacy::Point,Geo.*=::geo::*";
        takes(&consumer(ir, other), "&::legacy::Point", &lower);
    }

    #[test]
    fn a_mapped_modules_type_moved_aside_is_named_as_it_is_declared() {
        // `Object_` is re-exported as `Object`; a prelude's name is not.
        let ir = "ir 1;\nmodule \"node:url\" { class Option { go(); } class Object { go(); } class JSValue { go(); } export { Option, Object, JSValue }; }\nmodule \"app\" { take(o: \"node:url\".Option, ob: \"node:url\".Object, j: \"node:url\".JSValue); export { take }; }";
        let out = consumer(ir, "node:*=::node_sys::*");
        for item in [
            "use ::node_sys::url::Option_;",
            "use ::node_sys::url::Object as Object_;",
            "use ::node_sys::url::JsValue_;",
            "pub fn take(o: &Option_, ob: &Object_, j: &JsValue_);",
        ] {
            assert!(out.contains(item), "no `{item}` in:\n{out}");
        }
    }

    #[test]
    fn a_type_cased_as_a_name_of_wasm_bindgens_prelude_is_moved_aside() {
        let ir = "ir 1;\nclass JSValue { go(): Any; }\nclass JSCast { go(); }\ntake(v: JSValue, c: JSCast): Any;";
        let ir = ts_gen_abi::text::parse(ir).expect("the IR parses");
        let (out, _) = crate::generate_from_ir(ir, None, |_| {}, &GenerateOptions::new()).unwrap();
        for item in [
            "pub type JsValue_;",
            "pub fn go(this: &JsValue_) -> JsValue;",
            "pub type JsCast_;",
            "pub fn take(v: &JsValue_, c: &JsCast_) -> JsValue;",
        ] {
            assert!(out.contains(item), "no `{item}` in:\n{out}");
        }
    }

    #[test]
    fn an_external_type_is_named_bare_under_a_use() {
        let ir = "ir 1;\nclass Blob {}\nsend(b: Blob, a: ArrayBuffer, i: Disposable);
            enum UriErr { @js(instance = URIError) URIError(Str); @fallback Error(Str); }
            enum LostErr { @js(instance = Nowhere) Nowhere(Str); @fallback Error(Str); }
            decode(): str throws UriErr;\nlose(): str throws LostErr;\nlost(x: Missing);";
        let ir = ts_gen_abi::text::parse(ir).expect("the IR parses");
        let (out, diagnostics) =
            crate::generate_from_ir(ir, None, |_| {}, &GenerateOptions::new()).unwrap();
        for item in [
            "#[allow(dead_code)]\nuse ::web_sys::Blob;",
            "#[allow(dead_code)]\nuse JsValue as Disposable;",
            "#[allow(dead_code)]\nuse JsValue as Nowhere;",
            "pub fn send(b: &Blob, a: &ArrayBuffer, i: &Disposable);",
            "pub fn decode() -> Result<String, UriError>;",
            "pub fn lose() -> Result<String, Nowhere>;",
        ] {
            assert!(out.contains(item), "no `{item}` in:\n{out}");
        }
        assert!(
            !out.contains("pub type Blob")
                && !out.contains("fn lost")
                && !out.contains("UriError;"),
            "{out}"
        );
        let unresolved =
            |name: &str| format!("Unresolved type `{name}`. Use --external to map this type.");
        assert_eq!(
            diagnostics.errors,
            [unresolved("Disposable"), unresolved("Nowhere")]
        );
        let skipped = "`lost`: no binding for `Missing`, which the IR doesn't declare; skipped";
        assert_eq!(diagnostics.warnings, [skipped]);
    }

    #[test]
    fn an_external_type_is_used_under_its_name_cased_apart_from_a_declared_one() {
        let ir = "ir 1;\nclass Url { go(); }\nclass URL {}\nclass DOMException {}\nclass Blob {}
            namespace inner { class Blob { go(); } take(mine: Blob, theirs: .Blob); }
            take(u: URL, v: Url, d: DOMException, b: Blob);\nclass Pkg {}\nclass PKG {}\nboth(x: Pkg, y: PKG);";
        let ir = ts_gen_abi::text::parse(ir).expect("the IR parses");
        let externals =
            |map: &mut crate::externals::ExternalMap| map.add_mappings("Pkg=::a::Pkg,PKG=::b::Pkg");
        let (out, diagnostics) =
            crate::generate_from_ir(ir, None, externals, &GenerateOptions::new()).unwrap();
        for item in [
            "#[allow(dead_code)]\nuse ::web_sys::DomException;",
            // A type the output declares keeps its name, in any module.
            "#[allow(dead_code)]\nuse ::web_sys::Url as Url2;",
            "#[allow(dead_code)]\nuse ::web_sys::Blob as Blob2;",
            "pub fn take(u: &Url2, v: &Url, d: &DomException, b: &Blob2);",
            "pub fn take(mine: &Blob, theirs: &Blob2);",
            // As does the first of two paths to use it.
            "#[allow(dead_code)]\nuse ::a::Pkg;",
            "#[allow(dead_code)]\nuse ::b::Pkg as Pkg2;",
            "pub fn both(x: &Pkg, y: &Pkg2);",
        ] {
            assert!(out.contains(item), "no `{item}` in:\n{out}");
        }
        assert_eq!(diagnostics.warnings, [""; 0]);
    }

    #[test]
    fn a_lib_iterator_is_the_iterator_of_js_sys() {
        let ir = "ir 1;\ninterface Entries<T> extends IteratorObject<T> { keys(): ArrayIterator<f64>; values(): MapIterator<T>; each(): SetIterator<str>; read(): AsyncIteratorObject<str>; }";
        let out = crate::rust(ir, &GenerateOptions::new());
        for item in [
            "# [wasm_bindgen (extends = Iterator , extends = Object , is_type_of = JsValue :: is_object)]\n    #[derive(Debug, Clone, PartialEq, Eq)]\n    pub type Entries",
            "pub fn keys<T: ::wasm_bindgen::JsGeneric>(this: &Entries<T>) -> Iterator<Number>;",
            "pub fn values<T: ::wasm_bindgen::JsGeneric>(this: &Entries<T>) -> Iterator<T>;",
            "pub fn each<T: ::wasm_bindgen::JsGeneric>(this: &Entries<T>) -> Iterator<JsString>;",
            "pub fn read<T: ::wasm_bindgen::JsGeneric>(this: &Entries<T>) -> AsyncIterator<JsString>;",
        ] {
            assert!(out.contains(item), "no `{item}` in:\n{out}");
        }
        assert_eq!(crate::warnings(ir, &GenerateOptions::new()), "");
    }

    #[test]
    fn a_memberless_class_with_type_parameters_is_the_crates_of_its_name() {
        let ir = "ir 1;\nclass WeakMap<T1, T2> {}\nclass Headers<T> {}\nclass Jt extends WeakMap<Object, F64> {}\nsend(w: WeakMap<Object, F64>, h: Headers<str>): WeakMap<Object, F64>;";
        let out = crate::rust(ir, &GenerateOptions::new());
        for item in [
            "# [wasm_bindgen (extends = WeakMap , extends = Object)]",
            "pub fn send(w: &WeakMap, h: &Headers) -> WeakMap;",
        ] {
            assert!(out.contains(item), "no `{item}` in:\n{out}");
        }
        assert!(!out.contains("pub type WeakMap"), "{out}");
        let bare = |name: &str| {
            format!(
                "generic type arguments on `{name}<...>` are not emitted (target is not a \
                 locally-declared generic type), using bare `{name}`"
            )
        };
        let said = [bare("WeakMap"), bare("Headers")].join("\n");
        assert_eq!(crate::warnings(ir, &GenerateOptions::new()), said);
    }

    #[test]
    fn a_root_naming_nothing_is_warned_of() {
        let ir = ts_gen_abi::text::parse("ir 1;").expect("the IR parses");
        let roots = vec![ts_gen_abi::surface::Root::Module("zz".into())];
        let options = GenerateOptions::new().roots(roots);
        let (_, diagnostics) = crate::generate_from_ir(ir, None, |_| {}, &options).unwrap();
        let missing = "`--export zz`: no module or declaration named `zz` in the IR";
        assert_eq!(diagnostics.warnings, [missing]);
    }
    fn generate(ir: &str, external: &str, roots: &[&str]) -> (String, crate::Diagnostics) {
        let ir = ts_gen_abi::text::parse(ir).expect("the IR parses");
        let roots = roots
            .iter()
            .map(|m| ts_gen_abi::surface::Root::Module(m.to_string()));
        let options = GenerateOptions::new().roots(roots.collect());
        crate::generate_from_ir(ir, None, |map| map.add_mappings(external), &options).unwrap()
    }

    #[test]
    fn a_module_an_external_covers_is_another_crates() {
        let ir = "ir 1;\nmodule \"x:foo\" { class Foo { go(); } export { Foo }; }
            module \"x:uses\" { take(f: \"x:foo\".Foo); export { take }; }";
        let (out, diagnostics) = generate(ir, "x:foo=::other::foo", &["x:uses", "x:foo"]);
        for item in [
            "#[allow(dead_code)]\nuse ::other::foo::Foo;",
            "pub fn take(f: &Foo);",
        ] {
            assert!(out.contains(item), "no `{item}` in:\n{out}");
        }
        assert!(!out.contains("pub type Foo"), "{out}");
        assert!(
            diagnostics.warnings.is_empty(),
            "{:?}",
            diagnostics.warnings
        );
    }

    #[test]
    fn a_lib_enum_an_external_maps_is_that_crates() {
        let ir = "ir 1;\nf(s: Intl.NumberFormatOptionsStyle, p: DateToPrimitiveResult): DateToPrimitiveResult;";
        let external =
            "Intl.NumberFormatOptionsStyle=::my_intl::Style,DateToPrimitiveResult=::my::Prim";
        let (out, diagnostics) = generate(ir, external, &[]);
        for item in [
            "#[allow(dead_code)]\nuse ::my::Prim as DateToPrimitiveResult;",
            "pub fn f(s: ::my_intl::Style, p: &DateToPrimitiveResult) -> DateToPrimitiveResult;",
            "pub fn f_with_str(s: ::my_intl::Style, p: &str) -> DateToPrimitiveResult;",
            "pub fn f_with_f64(s: ::my_intl::Style, p: f64) -> DateToPrimitiveResult;",
        ] {
            assert!(out.contains(item), "no `{item}` in:\n{out}");
        }
        assert!(!out.contains("pub enum"), "{out}");
        assert_eq!(diagnostics.warnings, [""; 0]);
        assert_eq!(diagnostics.errors, [""; 0]);
    }

    #[test]
    fn a_module_an_external_covers_in_part_is_warned_of() {
        let ir = "ir 1;\nmodule \"m\" { class Foo {} class Bar {} doIt(); doIt(n: f64); get maxDepth(): f64; const maxSize: u8 = 1; export { Foo, Bar, doIt, maxDepth, maxSize }; }";
        let (out, diagnostics) = generate(ir, "Foo=::other::Foo", &["m"]);
        let partial = "module \"m\" partially externalised; emitting bindings for unresolved \
                       types: Bar, do_it, max_depth, MAX_SIZE";
        assert_eq!(diagnostics.warnings, [partial]);
        assert!(
            out.contains("pub type Bar;") && !out.contains("pub type Foo;"),
            "{out}"
        );
    }
}
