//! `ts-gen-wasm-bindgen`: generate `wasm-bindgen` Rust bindings from
//! TypeScript `.d.ts` files.
//!
//! The main entry point is [`generate`], which takes a parsed IR [`Module`]
//! (from [`ts_gen::parse`] or [`ts_gen::parse_source`]) and produces
//! formatted Rust source code as a string.

pub mod classes;
pub mod enums;
pub mod error_enum;
mod families;
pub mod from_ir;
pub mod functions;
pub(crate) mod inline_wrappers;
mod ir_callables;
mod ir_types;
pub(crate) mod keyed;
pub mod model;
pub(crate) mod null_arms;
pub mod signatures;
pub mod subtyping;
pub mod surface;
mod type_params;
pub mod typemap;

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;

use proc_macro2::TokenStream;
use quote::quote;

use ts_gen_model::ir::{InterfaceClassification, Module, TypeDeclaration, TypeKind, TypeRef};
use ts_gen_model::scope::ScopeId;
use ts_gen_model::util::diagnostics::DiagnosticCollector;

use typemap::CodegenContext;

/// Convert an optional doc string into `/// ...` doc-comment attributes.
///
/// Returns an empty `TokenStream` if `doc` is `None`.
pub(crate) fn doc_tokens(doc: &Option<String>) -> TokenStream {
    match doc {
        Some(text) => {
            let lines: Vec<TokenStream> = text
                .lines()
                .map(|line| {
                    // Non-empty lines get a leading space so the rendered
                    // doc reads `/// foo` rather than `///foo`. Empty
                    // lines stay bare so blank-line separators don't
                    // emit as a stray `#[doc = " "]`.
                    let line = if line.is_empty() {
                        String::new()
                    } else {
                        format!(" {line}")
                    };
                    quote! { #[doc = #line] }
                })
                .collect();
            quote! { #(#lines)* }
        }
        None => quote! {},
    }
}

/// How a `Promise<T>`-returning method or function is bound.
///
/// An `async fn` import calls JS when it is first polled. A sync binding
/// returning the promise starts the call at once, so the promise can be
/// handed on (`ctx.wait_until(..)`, `Promise::race`) or awaited later.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum PromiseReturns {
    /// An `async fn name()` beside a sync `name_promise()` returning the
    /// promise.
    #[default]
    Both,
    /// One sync `name()` returning `Promise<T, E>`, started at the call. A
    /// synchronous throw is its rejection.
    Promise,
    /// Only the `async fn name()`.
    Async,
}

/// Options for controlling code generation output.
#[derive(Debug, Clone, Default)]
pub struct GenerateOptions {
    /// Rust path of the default error type for fallible bindings
    /// (`@throws`-less callables that catch JS exceptions); `None`
    /// means wasm-bindgen's `JsValue`. Bindings whose `@throws`
    /// JSDoc names a specific type still use that type.
    ///
    /// wasm-bindgen's `catch` lowers to `take_last_exception()?`, so
    /// any type implementing `From<JsValue>` works here: a project's
    /// own error enum, or `::js_sys::Error` for the typed `Error`
    /// API (`message`, `name`, `cause`, …). The trade-off with a
    /// `js_sys` class is that JS code throwing a non-Error value
    /// (`throw "oops"`) is an unchecked cast at the FFI boundary.
    error_type: Option<String>,

    /// When `true`, a sync method or function that would otherwise get a
    /// trapping primary plus a `try_<name>` companion is emitted once,
    /// under the primary name, with `catch` and a `Result` return.
    /// `@throws {never}` still yields an infallible binding; async
    /// callables, constructors and setters are unaffected.
    fallible: bool,

    /// How promise returns are bound (see [`PromiseReturns`]).
    promise_returns: PromiseReturns,

    /// Name of a generated error enum collecting every type named in a
    /// `@throws` across the output, with `From<JsValue>` dispatching by
    /// `instanceof` (most derived class first) and an `Other(JsValue)`
    /// fallback. When set, every `@throws`-typed binding returns
    /// `Result<T, ThisEnum>` — a union keeps its members instead of
    /// collapsing to the LUB, and a single type routes through the same
    /// enum so callers have one `?`-able type. Untyped bindings keep the
    /// `error_type` default. `None` keeps the LUB lowering.
    error_enum: Option<String>,

    /// Opt generic imports into wasm-bindgen's experimental
    /// per-monomorphization codegen. Type parameters are emitted without
    /// `JsGeneric` bounds and cross the ABI at their concrete Rust types.
    experimental_generic_mono: bool,

    /// Keep `T | null | undefined` three-state in the IR, as `T?!` (see
    /// the `strict_nullable` method).
    strict_nullable: bool,

    /// The output surface — the authoritative list of inputs (files /
    /// modules) whose declarations are emitted. The `--input` set
    /// still defines the *type universe* for resolution; `exports`
    /// only selects what gets emitted as public Rust code.
    ///
    /// * Empty → implicit default: emit every input file's global
    ///   declarations. No module-context declarations are emitted.
    /// * Non-empty → authoritative: emit exactly the listed files'
    ///   globals plus the listed modules' exports, and the types their
    ///   signatures reach. Each module is
    ///   emitted in a `pub mod` named by its specifier (`node:fs` →
    ///   `node::fs`), except the `--lib-name` module, which is emitted
    ///   at the top level.
    ///
    /// A module that is fully covered by `--external` is always
    /// suppressed from emission regardless of its presence here.
    exports: HashSet<ExportSpec>,
}

impl GenerateOptions {
    /// Create code-generation options with the default behavior.
    pub fn new() -> Self {
        Self::default()
    }

    /// Set the default error type for fallible bindings to a Rust path
    /// such as `crate::Error`. The type must implement `From<JsValue>`.
    pub fn error_type(mut self, path: impl Into<String>) -> Self {
        self.error_type = Some(path.into());
        self
    }

    /// Shorthand for [`error_type`](Self::error_type) with
    /// `::js_sys::Error`; `false` restores the `JsValue` default.
    pub fn errors_as_error(mut self, enabled: bool) -> Self {
        self.error_type = enabled.then(|| "::js_sys::Error".to_string());
        self
    }

    /// Configure whether sync callables emit a single `Result` form.
    pub fn fallible(mut self, enabled: bool) -> Self {
        self.fallible = enabled;
        self
    }

    /// Choose how promise returns are bound.
    pub fn promise_returns(mut self, mode: PromiseReturns) -> Self {
        self.promise_returns = mode;
        self
    }

    /// Generate an enum of this name over every `@throws` type and
    /// return it from every `@throws`-typed binding.
    pub fn error_enum(mut self, name: impl Into<String>) -> Self {
        self.error_enum = Some(name.into());
        self
    }

    /// Configure wasm-bindgen's experimental per-monomorphization codegen.
    pub fn experimental_generic_mono(mut self, enabled: bool) -> Self {
        self.experimental_generic_mono = enabled;
        self
    }

    /// Keep `T | null | undefined` and `x?: T | null` three-state, as the
    /// IR's `T?!`: a read is `Option<Nullable<T>>` and a write gains a
    /// `_with_null` form. By default they're `T?`, which reads as
    /// `Option<T>` and writes `undefined`. `T | null` reads as `Option<T>`
    /// either way.
    pub fn strict_nullable(mut self, enabled: bool) -> Self {
        self.strict_nullable = enabled;
        self
    }

    /// Select the input files and modules emitted as public Rust code.
    pub fn exports(mut self, exports: HashSet<ExportSpec>) -> Self {
        self.exports = exports;
        self
    }
}

/// A single entry in [`GenerateOptions::exports`].
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum ExportSpec {
    /// Canonical path of an input file whose globals are emitted.
    File(PathBuf),
    /// JS module specifier whose declarations are emitted in its
    /// `pub mod`.
    Module(String),
    /// Public name of an export, optionally dotted through namespaces.
    /// Emits that export of every file's globals and every module, as if
    /// its root were listed with only that export in it.
    Decl(String),
}

/// Generate Rust source code from a parsed IR module + global context.
///
/// Returns the formatted source as a string, ready to be written to a file.
pub fn generate(
    module: &Module,
    gctx: &ts_gen_model::context::GlobalContext,
) -> anyhow::Result<String> {
    generate_with_options(module, gctx, &GenerateOptions::default())
}

/// Generate Rust source code with explicit options.
pub fn generate_with_options(
    module: &Module,
    gctx: &ts_gen_model::context::GlobalContext,
    options: &GenerateOptions,
) -> anyhow::Result<String> {
    let (tokens, diagnostics) = generate_tokens(module, gctx, options)?;
    diagnostics.emit();
    format_tokens(tokens, options)
}

/// [`generate_with_options`], giving the generator's diagnostics instead of
/// printing them.
pub fn generate_with_diagnostics(
    module: &Module,
    gctx: &ts_gen_model::context::GlobalContext,
    options: &GenerateOptions,
) -> anyhow::Result<(String, DiagnosticCollector)> {
    let (tokens, diagnostics) = generate_tokens(module, gctx, options)?;
    Ok((format_tokens(tokens, options)?, diagnostics))
}

fn format_tokens(tokens: TokenStream, options: &GenerateOptions) -> anyhow::Result<String> {
    // Validate that the tokens are valid Rust syntax.
    let mut file = syn::parse2::<syn::File>(tokens.clone()).map_err(|e| {
        anyhow::anyhow!("generated tokens are not valid syn:\n{e}\n\nTokens:\n{tokens}")
    })?;
    inline_wrappers::apply(&mut file);
    split_unshared_views(&mut file.items);
    signatures::state_abi_bounds(
        &mut file.items,
        options.promise_returns == PromiseReturns::Promise,
    );
    inline_wrappers::copy_abi_bounds(&mut file.items);
    null_arms::apply(&mut file.items);
    let formatted = rustfmt(&quote::ToTokens::to_token_stream(&file).to_string())?;
    // Prepend a header comment. Line comments don't survive `quote!`
    // token generation, so they have to be emitted as plain text
    // after formatting.
    Ok(format!(
        "// Generated by ts-gen. Do not edit.\n\n{formatted}"
    ))
}

/// Placeholder `slice` value for [`typemap::SliceMode::UnsharedView`], which
/// [`split_unshared_views`] replaces before the output is rendered.
pub(crate) const UNSHARED_VIEW: &str = "__ts_gen_unshared_view";

/// Split every extern fn with a [`typemap::SliceMode::UnsharedView`]
/// argument into a `view` without `target_feature = "atomics"` and a `copy`
/// with it. An atomics build's memory is shared, so a view there would be a
/// `SharedArrayBuffer` view the callee rejects. Only a whole-fn `#[cfg]`
/// reaches wasm-bindgen: it reads a parameter's `cfg_attr` unevaluated.
fn split_unshared_views(items: &mut [syn::Item]) {
    for item in items {
        match item {
            syn::Item::Mod(syn::ItemMod {
                content: Some((_, items)),
                ..
            }) => split_unshared_views(items),
            syn::Item::ForeignMod(foreign) => {
                foreign.items = std::mem::take(&mut foreign.items)
                    .into_iter()
                    .flat_map(|item| match item {
                        syn::ForeignItem::Fn(f) if has_unshared_view(&f) => {
                            let mut fns = vec![syn::ForeignItem::Fn(with_unshared_views(
                                &f,
                                syn::parse_quote!(#[cfg(not(target_feature = "atomics"))]),
                                "view",
                            ))];
                            // A copy's writes never reach a `&mut [T]`, so a
                            // written view has no atomics form.
                            if !has_unshared_mut_view(&f) {
                                fns.push(syn::ForeignItem::Fn(with_unshared_views(
                                    &f,
                                    syn::parse_quote!(#[cfg(target_feature = "atomics")]),
                                    "copy",
                                )));
                            }
                            fns
                        }
                        item => vec![item],
                    })
                    .collect();
            }
            _ => {}
        }
    }
}

fn unshared_view_attr() -> syn::Attribute {
    syn::parse_quote!(#[wasm_bindgen(slice = #UNSHARED_VIEW)])
}

fn has_unshared_view(f: &syn::ForeignItemFn) -> bool {
    let marker = unshared_view_attr();
    f.sig.inputs.iter().any(|arg| match arg {
        syn::FnArg::Typed(pat) => pat.attrs.contains(&marker),
        syn::FnArg::Receiver(_) => false,
    })
}

fn has_unshared_mut_view(f: &syn::ForeignItemFn) -> bool {
    let marker = unshared_view_attr();
    f.sig.inputs.iter().any(|arg| match arg {
        syn::FnArg::Typed(pat) => pat.attrs.contains(&marker) && is_mut_slice(&pat.ty),
        syn::FnArg::Receiver(_) => false,
    })
}

/// `&mut [T]`, or `Option<&mut [T]>`.
fn is_mut_slice(t: &syn::Type) -> bool {
    match t {
        syn::Type::Reference(r) => r.mutability.is_some(),
        syn::Type::Path(p) => p.path.segments.last().is_some_and(|s| match &s.arguments {
            syn::PathArguments::AngleBracketed(a) if s.ident == "Option" => a
                .args
                .iter()
                .any(|a| matches!(a, syn::GenericArgument::Type(t) if is_mut_slice(t))),
            _ => false,
        }),
        _ => false,
    }
}

fn with_unshared_views(
    f: &syn::ForeignItemFn,
    cfg: syn::Attribute,
    mode: &str,
) -> syn::ForeignItemFn {
    let marker = unshared_view_attr();
    let mut f = f.clone();
    f.attrs.insert(0, cfg);
    for arg in &mut f.sig.inputs {
        if let syn::FnArg::Typed(pat) = arg {
            for attr in &mut pat.attrs {
                if *attr == marker {
                    *attr = syn::parse_quote!(#[wasm_bindgen(slice = #mode)]);
                }
            }
        }
    }
    f
}

/// Format Rust source via `rustfmt`.
///
/// Falls back to `prettyplease` if `rustfmt` is not available.
fn rustfmt(code: &str) -> anyhow::Result<String> {
    use std::io::Write;
    use std::process::{Command, Stdio};

    let mut child = match Command::new("rustfmt")
        .arg("--edition=2021")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
    {
        Ok(child) => child,
        Err(_) => {
            let file = syn::parse_str::<syn::File>(code)?;
            return Ok(prettyplease::unparse(&file));
        }
    };

    child.stdin.take().unwrap().write_all(code.as_bytes())?;

    let output = child.wait_with_output()?;
    if output.status.success() {
        Ok(String::from_utf8(output.stdout)?)
    } else {
        let file = syn::parse_str::<syn::File>(code)?;
        Ok(prettyplease::unparse(&file))
    }
}

/// `std/std.tw`, the JS standard library as a lib IR.
fn std_ir() -> &'static ts_gen_abi::ir::Ir {
    static STD: std::sync::OnceLock<ts_gen_abi::ir::Ir> = std::sync::OnceLock::new();
    STD.get_or_init(|| ts_gen_abi::text::parse(ts_gen::STD_IR).expect("std/std.tw parses"))
}

/// Generate the token stream for a parsed module: lower it to the IR, and
/// generate from that alone.
fn generate_tokens(
    module: &Module,
    gctx: &ts_gen_model::context::GlobalContext,
    options: &GenerateOptions,
) -> anyhow::Result<(TokenStream, DiagnosticCollector)> {
    // The input's lib types resolve against std (`with std`).
    let opts = ts_gen::lower::Options {
        with: vec![std_ir().clone()],
        strict_nullable: options.strict_nullable,
        ..Default::default()
    };
    let lowered = ts_gen::lower::lower_with(module, gctx, &opts);
    let externals =
        |map: &mut ts_gen_model::external_map::ExternalMap| *map = gctx.external_map.clone();
    let lib_name = module.lib_name.as_deref();
    let (tokens, mut diagnostics) = tokens_from_ir(lowered.ir, lib_name, externals, options)?;
    // The producer's warnings of what it left out, printed here only while
    // this entry lowers.
    let mut said = HashSet::new();
    for message in lowered.unlowered.iter().map(|u| &u.message) {
        if said.insert(message) {
            diagnostics.warn(message.as_str());
        }
    }
    Ok((tokens, diagnostics))
}

/// Generate Rust source from an IR alone, its keys as written.
/// `externals` sets up the external map.
pub fn generate_from_ir(
    ir: ts_gen_abi::ir::Ir,
    lib_name: Option<&str>,
    externals: impl FnOnce(&mut ts_gen_model::external_map::ExternalMap),
    options: &GenerateOptions,
) -> anyhow::Result<(String, DiagnosticCollector)> {
    let (tokens, diagnostics) = tokens_from_ir(ir, lib_name, externals, options)?;
    Ok((format_tokens(tokens, options)?, diagnostics))
}

fn tokens_from_ir(
    keyed: ts_gen_abi::ir::Ir,
    lib_name: Option<&str>,
    externals: impl FnOnce(&mut ts_gen_model::external_map::ExternalMap),
    options: &GenerateOptions,
) -> anyhow::Result<(TokenStream, DiagnosticCollector)> {
    let ir = model::erased(&keyed, &[std_ir()]);
    let model = model::build(&ir, &[std_ir()], lib_name, externals);
    let (module, gctx) = (&model.module, &model.gctx);
    let surface = surface::Surface::build(&model, &ir, options);
    let emitted = surface.emitted();
    let mut locations = model.locations.clone();
    locations.retain(|id, _| emitted.contains(id));
    let mut ir = from_ir::IrDecls::new(ir, locations);
    let mut cgctx = CodegenContext::from_module_full(module, gctx, options, Some(&surface))?;
    if options.experimental_generic_mono {
        ir.monomorphize();
    }
    cgctx.ir = Some(ir);
    cgctx.keyed = Some(keyed::Keyed::new(keyed, vec![std_ir()], emitted));
    let cgctx = cgctx;

    let preamble = quote! {
        #[allow(unused_imports)]
        use wasm_bindgen::prelude::*;
        #[allow(unused_imports)]
        use js_sys::*;
    };

    // Partial-coverage diagnostic: when a module is explicitly
    // emitted but only *some* of its types resolve through the
    // external map, the user has a mismatch — call it out so they
    // can either expand the external map to cover the rest or drop
    // the partial mapping.
    let mut module_groups: std::collections::BTreeMap<
        std::rc::Rc<str>,
        Vec<ts_gen_model::context::TypeId>,
    > = std::collections::BTreeMap::new();
    for &type_id in &module.types {
        let decl = gctx.get_type(type_id);
        if let ts_gen_model::ir::ModuleContext::Module(m) = &decl.module_context {
            module_groups.entry(m.clone()).or_default().push(type_id);
        }
    }
    for (spec, ids) in &module_groups {
        if cgctx.externalised_modules.contains(spec.as_ref()) {
            continue;
        }
        if !options
            .exports
            .contains(&ExportSpec::Module(spec.to_string()))
        {
            continue;
        }
        let unresolved = cgctx.external_module_unresolved(spec, ids);
        if !unresolved.is_empty() && unresolved.len() < ids.len() {
            cgctx.warn(format!(
                "module \"{spec}\" partially externalised; emitting bindings for \
                 unresolved types: {}",
                unresolved.join(", ")
            ));
        }
    }

    let mut root = ModTree::default();
    for &type_id in &module.types {
        for decl in surface.get(type_id) {
            root.at(&cgctx.module_path(&decl.module_context)).insert(
                type_id,
                decl,
                Vec::new(),
                &surface,
            );
        }
    }
    let global_items = root.generate(&mut Vec::new(), &cgctx);
    cgctx.emit_path.replace(Vec::new());

    let error_enum = options.error_enum.as_deref().map(|name| {
        let mut names = error_enum::collect_throws_names(&module.types, &surface);
        if let Some(ir) = &cgctx.ir {
            names = error_enum::ir_throws_names(names, &ir.error_classes(), &cgctx);
        }
        error_enum::generate_error_enum(name, &names, &cgctx)
    });

    for name in &surface.missing {
        cgctx.warn(format!(
            "`--export {name}`: no module or declaration named `{name}` in the input files"
        ));
    }

    // Dynamic-union enums synthesised during the per-declaration
    // emit pass. Lowering their payloads can record externals (a
    // `Worker` reachable only through a `<Name>Kind` arm), so they
    // are built before the `use` statements are collected.
    let dynamic_unions = generate_dynamic_unions(&cgctx);
    let instances: Vec<TokenStream> = cgctx
        .alias_instances
        .borrow()
        .iter()
        .map(|(.., union)| {
            let name = typemap::make_ident(union.instance.as_deref().unwrap_or_default());
            generate_union_alias_enum(
                &name,
                union,
                &cgctx,
                &ts_gen_model::ir::ModuleContext::Global,
            )
        })
        .collect();

    let external_uses = cgctx.external_use_tokens();

    let diagnostics = cgctx.take_diagnostics();
    let keyed = cgctx.keyed.as_ref().map(|k| k.support());

    let tokens = quote! {
        #preamble
        #external_uses
        #(#global_items)*
        #dynamic_unions
        #(#instances)*
        #error_enum
        #keyed
    };
    Ok((tokens, diagnostics))
}

/// Emit the synthesised dynamic-union enums collected on `cgctx`
/// during the per-declaration pass. Each enum lowers each member
/// type via the regular return-position path, resolved from the
/// scope and module of the union's first use site.
fn generate_dynamic_unions(cgctx: &CodegenContext) -> TokenStream {
    use ts_gen_model::ir::TypeRef as T;
    // Lowering a payload can register a further union (a list of a union as
    // an arm), so each entry is cloned out and the registry re-read by index.
    let entry = |i: usize| {
        let registry = cgctx.dynamic_unions.borrow();
        registry.by_key.get_index(i).map(|(_, info)| info.clone())
    };
    let enums: Vec<TokenStream> = (0..)
        .map_while(entry)
        .map(|info| {
            let enum_ident = typemap::make_ident(&info.rust_name);
            if info.merged_shapes.len() > 1 {
                let names: Vec<String> = info.merged_shapes.iter().map(|m| m.format_ts()).collect();
                cgctx.warn(format!(
                    "`{}` in one union can't be told apart at runtime; they share one `Object` arm \
                     of `{}`",
                    names.join("`, `"),
                    info.rust_name
                ));
            }
            let members = &info.members;
            let variants: Vec<TokenStream> = members
                .iter()
                .zip(dynamic_union_variant_names(members, cgctx.gctx))
                .map(|(m, variant_name)| {
                    let variant_ident = typemap::make_ident(&variant_name);
                    match m {
                        // Literal members become discriminant variants.
                        // `typemap::dynamic_union_members` only keeps
                        // number literals when every member is a 32-bit
                        // integer literal (a C-style enum), and widens
                        // boolean literals to `boolean`.
                        T::StringLiteral(s) => quote! { #variant_ident = #s },
                        T::NumberLiteral(n) if n.fract() == 0.0 => {
                            let lit = proc_macro2::Literal::i64_unsuffixed(n.abs() as i64);
                            let sign = (*n < 0.0).then(|| quote! { - });
                            quote! { #variant_ident = #sign #lit }
                        }
                        _ => {
                            let payload = typemap::to_syn_type(
                                m,
                                typemap::TypePosition::RETURN,
                                Some(cgctx),
                                info.scope,
                                &info.from_module,
                            );
                            quote! { #variant_ident(#payload) }
                        }
                    }
                })
                .collect();
            let fallback = info.fallback.then(|| quote! { , fallback });
            let has_payload = members.iter().any(|m| {
                !matches!(m, T::StringLiteral(_))
                    && !matches!(m, T::NumberLiteral(n) if n.fract() == 0.0)
            });
            let derives = enums::enum_derives(has_payload);
            quote! {
                #[wasm_bindgen(private #fallback)]
                #derives
                pub enum #enum_ident {
                    #(#variants),*
                }
            }
        })
        .collect();
    quote! { #(#enums)* }
}

/// Variant names for the members of a synthesised dynamic union, in member
/// order. A name already taken in the enum (a `string` arm next to a
/// `"String"` literal) is numbered, first-seen wins.
pub(crate) fn dynamic_union_variant_names(
    members: &[ts_gen_model::ir::TypeRef],
    gctx: &ts_gen_model::context::GlobalContext,
) -> Vec<String> {
    use ts_gen_model::ir::TypeRef as T;
    numbered(members.iter().map(|m| match m {
        T::StringLiteral(s) => ts_gen_model::util::naming::to_enum_variant(s),
        T::NumberLiteral(n) if n.fract() == 0.0 => {
            ts_gen_model::util::naming::number_literal_pascal(*n)
        }
        _ => dynamic_union_variant_name(m, gctx),
    }))
}

/// `names`, each one already taken numbered: the first seen keeps it.
pub(crate) fn numbered(names: impl Iterator<Item = String>) -> Vec<String> {
    let mut used = std::collections::HashSet::new();
    names
        .map(|base| {
            if used.insert(base.clone()) {
                return base;
            }
            (2..)
                .map(|i| format!("{base}{i}"))
                .find(|candidate| used.insert(candidate.clone()))
                .unwrap()
        })
        .collect()
}

/// Pick a Rust variant name for a `TypeRef` member of a synthesised
/// dynamic union.
///
/// Variants are named after the **Rust payload type** rather than
/// the TypeScript spelling, so the rendered enum reads consistently:
///
/// ```rust,ignore
/// pub enum ContentKind {
///     String(String),
///     F64(f64),
///     Bool(bool),
///     ArrayBuffer(ArrayBuffer),
///     Uint8Array(Uint8Array),    // not `ArrayBufferView` — that's the TS spelling
/// }
/// ```
///
/// The mapping mirrors `to_syn_type` at return position:
///
/// | TypeScript        | Rust (return)   | Variant name    |
/// | ----------------- | --------------- | --------------- |
/// | `string`          | `String`        | `String`        |
/// | `number`          | `f64`           | `F64`           |
/// | `bigint`          | `BigInt`        | `BigInt`        |
/// | `boolean`         | `bool`          | `Bool`          |
/// | `symbol`          | `Symbol`        | `Symbol`        |
/// | `ArrayBufferView` | `Uint8Array`    | `Uint8Array`    |
/// | `Foo` (named)     | `Foo`           | `Foo`           |
fn dynamic_union_variant_name(ty: &TypeRef, gctx: &ts_gen_model::context::GlobalContext) -> String {
    use ts_gen_model::ir::TypeRef as T;
    use ts_gen_model::util::naming::to_pascal_case;
    match ty {
        T::Boolean | T::BooleanLiteral(_) => "Bool".to_string(),
        T::Number | T::NumberLiteral(_) => "F64".to_string(),
        T::AbiScalar(s) if s.is_safe_integer() => format!("Safe{}", s.rust_ident().to_uppercase()),
        T::AbiScalar(s) => s.rust_ident().to_uppercase(),
        T::String | T::StringLiteral(_) => "String".to_string(),
        T::BigInt => "BigInt".to_string(),
        T::Void | T::Undefined => "Undefined".to_string(),
        T::Null => "Null".to_string(),
        T::Any
        | T::Unknown
        | T::PropertyKey
        | T::Intersection(_)
        | T::Mapped(_)
        | T::Template { .. }
        | T::ObjectLiteral(_)
        | T::Unresolved(_) => "JsValue".to_string(),
        T::Object => "Object".to_string(),
        T::Symbol => "Symbol".to_string(),
        // Return-position lowering specialises `ArrayBufferView` to
        // `Uint8Array` (see `to_syn_type`), so the variant name
        // matches the payload.
        T::ArrayBufferView => "Uint8Array".to_string(),
        T::TypedSlice(e, _) => e.typed_array().to_string(),
        // `Array<T>` / `T[]` lowers to `Vec<T>` in return position.
        T::Array(inner) => format!("VecOf{}", dynamic_union_variant_name(inner, gctx)),
        // A declaration the IR names by its id, by its own name.
        T::Reference { .. } if ir_types::declared(ty).is_some() => {
            let index = ir_types::declared(ty).and_then(|i| i.parse::<usize>().ok());
            let decl = index.and_then(|i| gctx.type_arena().get(i));
            to_pascal_case(decl.map_or("Unknown", |d| d.kind.name()))
        }
        T::Reference { segments, .. } => {
            // Use the last segment for qualified paths.
            to_pascal_case(segments.last().map(|s| s.as_str()).unwrap_or("Unknown"))
        }
        T::Tuple(_) => "Tuple".to_string(),
        T::Union(_) => "JsValue".to_string(),
        T::Function(_) => "Function".to_string(),
        T::Never | T::KeyOf(_) | T::IndexedAccess(..) => "JsValue".to_string(),
    }
}

/// The unit enum `id` from the IR, when there is one.
fn ir_unit_enum(
    cgctx: &CodegenContext,
    id: ts_gen_model::context::TypeId,
    name: &str,
    js_namespace: &[String],
) -> Option<TokenStream> {
    cgctx.ir.as_ref()?.unit_enum(id, name, js_namespace)
}

/// Generate tokens for a single declaration.
fn generate_declaration(
    id: ts_gen_model::context::TypeId,
    decl: &TypeDeclaration,
    cgctx: &CodegenContext,
    value_names: &mut functions::ValueNames,
) -> Option<TokenStream> {
    match &decl.kind {
        TypeKind::Class(c) => Some(classes::generate_class(
            c,
            &decl.module_context,
            Some(cgctx),
            decl.scope_id,
        )),
        TypeKind::Interface(i) => match classes::effective_classification(i, Some(cgctx)) {
            InterfaceClassification::ClassLike | InterfaceClassification::Unclassified => {
                Some(classes::generate_class_like_interface(
                    i,
                    &decl.module_context,
                    Some(cgctx),
                    &[],
                    decl.scope_id,
                ))
            }
            InterfaceClassification::Dictionary => Some(classes::generate_dictionary_extern(
                i,
                &decl.module_context,
                Some(cgctx),
                &[],
                decl.scope_id,
            )),
        },
        TypeKind::StringEnum(e) => Some(
            ir_unit_enum(cgctx, id, &e.name, &[]).unwrap_or_else(|| enums::generate_string_enum(e)),
        ),
        TypeKind::NumericEnum(e) => Some(
            ir_unit_enum(cgctx, id, &e.name, &[])
                .unwrap_or_else(|| enums::generate_numeric_enum(e, &[])),
        ),
        TypeKind::DiscriminatedUnion(_) | TypeKind::TsEnum(_) => {
            unreachable!("not in a model built from the IR")
        }
        TypeKind::Function(f) => Some(functions::generate_function(
            f,
            &decl.module_context,
            Some(cgctx),
            decl.scope_id,
            value_names,
        )),
        TypeKind::Variable(v) => Some(functions::generate_variable(
            v,
            &decl.module_context,
            Some(cgctx),
            &decl.doc,
            &[],
            decl.scope_id,
            value_names,
        )),
        TypeKind::TypeAlias(alias) => Some(generate_type_alias(
            alias,
            cgctx,
            decl.scope_id,
            &decl.module_context,
        )),
        // Namespaces are `ModTree` children.
        TypeKind::Namespace(_) => None,
    }
}

/// Generate output for a TypeAlias declaration:
/// `pub type WritableStream = Writable;`
fn generate_type_alias(
    alias: &ts_gen_model::ir::TypeAliasDecl,
    cgctx: &CodegenContext,
    scope: ScopeId,
    from_module: &ts_gen_model::ir::ModuleContext,
) -> TokenStream {
    // Local alias — only emit if the target resolves to a known type.
    // We only inspect bare references here; generic instantiations
    // and qualified paths flow through to `to_syn_type` unchanged.
    if let Some(target_name) = alias.target.as_ident() {
        let is_type_param = matches!(
            cgctx
                .gctx
                .scopes
                .resolve_binding(alias.body_scope, target_name),
            Some(ts_gen_model::scope::Binding::TypeParam)
        );
        let resolves_local = cgctx
            .gctx
            .scopes
            .resolve(alias.body_scope, target_name)
            .is_some_and(|id| cgctx.local_type_ids.contains(&id));
        if !is_type_param
            && !resolves_local
            && !ts_gen_model::external_map::JS_SYS_RESERVED.contains(&target_name)
        {
            cgctx.warn(format!(
                "Type alias `{}` targets unknown type `{target_name}`, skipping",
                alias.name
            ));
            return quote! {};
        }
    }

    let renamed = cgctx.renamed_locals.get(&alias.name);
    let name = typemap::make_ident(renamed.map_or(alias.name.as_str(), String::as_str));
    let public_alias = if renamed.is_some() && !typemap::is_prelude_reserved(&alias.name) {
        let public = typemap::make_ident(&alias.name);
        quote! { pub use #name as #public; }
    } else {
        quote! {}
    };

    if let Some(union) = cgctx.union_alias_of(alias) {
        let item = generate_union_alias_enum(&name, &union, cgctx, from_module);
        return quote! { #item #public_alias };
    }

    // The enum itself is emitted with the read enums.
    match cgctx.alias_enum(alias) {
        Some(named) if named == alias.name => return quote! {},
        Some(named) if alias.target.split_empties().is_none() => {
            let named = typemap::make_ident(&named);
            return quote! {
                #[allow(dead_code)]
                pub type #name = #named;
            };
        }
        _ => {}
    }

    let target = cgctx.alias_target(alias, from_module);

    // Identity — skip.
    if target.to_string() == alias.name {
        return quote! {};
    }

    // A union alias that erases names nothing a use site can't spell as
    // `JsValue`, and every use resolves through it to its members, so it
    // is dead. One that reaches itself is named by its uses, one moved
    // aside by a collision is re-exported, and a generic one is named by an
    // instantiation that can't be chased (`H.Either<number>` reaching an
    // unexported member), so those stay.
    let union_alias = cgctx
        .resolve_alias(&alias.name, scope)
        .is_some_and(|(target, _)| matches!(target.as_ref(), ts_gen_model::ir::TypeRef::Union(_)));
    if union_alias
        && renamed.is_none()
        && alias.type_params.is_empty()
        && target.to_string() == "JsValue"
    {
        return quote! {};
    }

    // Type-parameter declaration so aliases that mention generics
    // survive codegen: `pub type Handler<Env, Props> = …;` rather
    // than the bare `Handler = …` that would leave `Props`
    // undeclared. Type aliases use plain `<T, U>` (no `JsGeneric`
    // bound) — they're erased at use-site monomorphisation. Parameters
    // the target doesn't mention are dropped, matching every use site.
    // `None` for an alias without type parameters.
    let generics = match cgctx.alias_params(alias, from_module) {
        Some(params) => {
            let idents = alias
                .type_params
                .iter()
                .enumerate()
                .filter(|&(i, _)| params.kept[i])
                .map(|(i, tp)| {
                    let ident = typemap::make_ident(&tp.name);
                    match &tp.default {
                        Some(default) if params.defaulted[i] => {
                            let default = cgctx.alias_param_default(default, alias, from_module);
                            quote! { #ident = #default }
                        }
                        _ => quote! { #ident },
                    }
                })
                .collect::<Vec<_>>();
            if idents.is_empty() {
                quote! {}
            } else {
                quote! { <#(#idents),*> }
            }
        }
        None => quote! {},
    };

    quote! {
        #[allow(dead_code)]
        pub type #name #generics = #target;
        #public_alias
    }
}

/// The enum of a named union alias (see [`CodegenContext::union_alias`]):
/// a wasm-bindgen enum with one tuple variant per arm, which crosses the
/// ABI as the arm's value, and `From` conversions from each arm's natural
/// Rust argument, so a parameter taking `impl Into<Alias>` accepts any of
/// them. Its payloads and variant names are a read enum's, and where a read
/// can tell the arms apart it is the alias's read type too, the shape arm
/// last as its `fallback`.
///
/// Under per-monomorphization the alias's name is a trait instead, which
/// each arm's argument types implement, so an argument taking `impl Alias`
/// crosses the ABI as the arm's own type; the enum is `<Alias>Kind` and
/// implements the trait too, so a read can be passed straight back.
fn generate_union_alias_enum(
    name: &syn::Ident,
    union: &typemap::UnionAlias,
    cgctx: &CodegenContext,
    from_module: &ts_gen_model::ir::ModuleContext,
) -> TokenStream {
    use ts_gen_model::ir::TypeRef;
    let enum_name = union
        .kind
        .as_deref()
        .map_or_else(|| name.clone(), typemap::make_ident);
    // A handle converts by value and by reference (a clone of the handle).
    let handle = |ty: &TokenStream| {
        vec![
            (ty.clone(), quote! { value }),
            (quote! { &#ty }, quote! { value.clone() }),
        ]
    };
    let mut arms: Vec<&TypeRef> = Vec::new();
    let mut payloads: Vec<TokenStream> = Vec::new();
    let mut sources: Vec<Vec<(TokenStream, TokenStream)>> = Vec::new();
    let mut arguments: Vec<TokenStream> = Vec::new();
    let mut viewed: Vec<bool> = Vec::new();
    for arm in &union.arms {
        // A view is written as the `Object` an argument takes, from any
        // typed array or `DataView`.
        let views = (arm == &TypeRef::ArrayBufferView).then(|| {
            ts_gen_model::ir::TypedArrayElement::typed_arrays()
                .chain(["DataView"])
                .map(|n| {
                    let n = typemap::make_ident(n);
                    quote! { ::js_sys::#n }
                })
                .collect::<Vec<_>>()
        });
        let arm = match arm {
            TypeRef::ArrayBufferView => &TypeRef::Object,
            arm => arm,
        };
        let payload = typemap::to_syn_type(
            arm,
            typemap::TypePosition::RETURN,
            Some(cgctx),
            union.scope,
            from_module,
        );
        // Two arms lowering alike are one variant.
        if payloads
            .iter()
            .any(|p| p.to_string() == payload.to_string())
        {
            continue;
        }
        // Each source type with the expression turning `value` into the
        // payload, and the argument types the trait takes for the arm.
        let (from, args) = match arm {
            TypeRef::String => {
                let string = quote! { ::std::string::String };
                let js = quote! { ::js_sys::JsString };
                (
                    vec![
                        (quote! { &str }, quote! { #string::from(value) }),
                        (string.clone(), quote! { value }),
                        (quote! { &#string }, quote! { value.clone() }),
                        (js.clone(), quote! { #string::from(value) }),
                        (quote! { &#js }, quote! { #string::from(value) }),
                    ],
                    // As `JsStringLike` takes.
                    vec![
                        quote! { &str },
                        string.clone(),
                        quote! { &#string },
                        quote! { &::std::boxed::Box<str> },
                        quote! { &::std::borrow::Cow<'_, str> },
                        js.clone(),
                        quote! { &#js },
                    ],
                )
            }
            TypeRef::Number | TypeRef::Boolean => (
                vec![(payload.clone(), quote! { value })],
                vec![payload.clone()],
            ),
            _ => (
                handle(&payload),
                vec![payload.clone(), quote! { &#payload }],
            ),
        };
        let (mut from, mut args) = (from, args);
        for view in views.iter().flatten() {
            from.push((view.clone(), quote! { #payload::from(value) }));
            from.push((quote! { &#view }, quote! { #payload::from(value.clone()) }));
            args.extend([view.clone(), quote! { &#view }]);
        }
        viewed.push(views.is_some());
        arms.push(arm);
        payloads.push(payload);
        sources.push(from);
        for arg in args {
            if !arguments.iter().any(|a| a.to_string() == arg.to_string()) {
                arguments.push(arg);
            }
        }
    }
    let arms: Vec<TypeRef> = arms.into_iter().cloned().collect();
    let mut variants = Vec::new();
    let mut conversions = Vec::new();
    let mut expected = Vec::new();
    for ((((variant_name, payload), from), arm), viewed) in
        dynamic_union_variant_names(&arms, cgctx.gctx)
            .into_iter()
            .zip(&payloads)
            .zip(sources)
            .zip(&arms)
            .zip(viewed)
    {
        expected.push(match arm {
            _ if viewed => "ArrayBufferView".to_string(),
            TypeRef::String => "string".to_string(),
            TypeRef::Number => "number".to_string(),
            TypeRef::Boolean => "boolean".to_string(),
            // The arm's own type name, which the impl is for and a user can
            // search for, rather than the PascalCased variant name.
            _ => {
                let path = payload.to_string().replace(' ', "");
                path.rsplit("::").next().unwrap_or(&path).to_string()
            }
        });
        let variant = typemap::make_ident(&variant_name);
        variants.push(quote! { #variant(#payload) });
        for (source, expr) in from {
            conversions.push(quote! {
                impl ::core::convert::From<#source> for #enum_name {
                    fn from(value: #source) -> Self {
                        Self::#variant(#expr)
                    }
                }
            });
        }
    }
    let fallback = union.fallback.then(|| quote! { , fallback });
    let derives = enums::enum_derives(true);
    let item = quote! {
        #[wasm_bindgen(private #fallback)]
        #derives
        pub enum #enum_name {
            #(#variants),*
        }
        #(#conversions)*
    };
    if union.kind.is_none() {
        return item;
    }
    // rustc lists only a few implementors, and a string arm alone brings
    // seven, so the error names the alias's arms instead.
    let message = format!("`{{Self}}` is not a `{name}`");
    let label = match expected.split_last() {
        Some((last, [])) => format!("expected {last}"),
        Some((last, rest)) => format!("expected {} or {last}", rest.join(", ")),
        None => String::new(),
    };
    quote! {
        #[diagnostic::on_unimplemented(message = #message, label = #label)]
        pub trait #name: ::wasm_bindgen::convert::IntoWasmAbi {}
        #(impl #name for #arguments {})*
        impl #name for #enum_name {}
        #item
    }
}

/// `js_namespace = "Outer"` for one segment, `js_namespace = ["Outer",
/// "Inner"]` for a nested namespace, so a member binds to its full JS path.
pub(crate) fn js_namespace_attr(js_namespace: &[String]) -> Option<TokenStream> {
    match js_namespace {
        [] => None,
        [ns] => Some(quote! { js_namespace = #ns }),
        segments => Some(quote! { js_namespace = [#(#segments),*] }),
    }
}

/// The top level of the output, or one `pub mod` in it. A declared module
/// (`node:fs` → `node::fs`) and a namespace each get one, and share it when
/// their paths meet, as `cloudflare:email` and a global
/// `namespace Cloudflare` do under `cloudflare`.
#[derive(Default)]
struct ModTree<'d> {
    entries: Vec<ModEntry<'d>>,
    children: HashMap<String, ModTree<'d>>,
    /// The other public names of each child's namespace, which alias it.
    aliases: HashMap<String, Vec<String>>,
}

enum ModEntry<'d> {
    /// A declaration and the JS path of the namespaces enclosing it.
    Item(
        ts_gen_model::context::TypeId,
        &'d TypeDeclaration,
        Vec<String>,
    ),
    /// A child `pub mod`, at the position of its first declaration.
    Mod(String),
}

impl<'d> ModTree<'d> {
    fn child(&mut self, name: &str) -> &mut ModTree<'d> {
        if !self.children.contains_key(name) {
            self.entries.push(ModEntry::Mod(name.to_string()));
        }
        self.children.entry(name.to_string()).or_default()
    }

    fn at(&mut self, path: &[String]) -> &mut ModTree<'d> {
        path.iter().fold(self, |node, name| node.child(name))
    }

    /// Add `decl`, whose enclosing namespaces have the JS path
    /// `js_namespace`. A namespace becomes a child holding those of its
    /// members that are in the surface, under the name it binds by in JS.
    fn insert(
        &mut self,
        id: ts_gen_model::context::TypeId,
        decl: &'d TypeDeclaration,
        mut js_namespace: Vec<String>,
        surface: &'d surface::Surface<'d>,
    ) {
        match &decl.kind {
            TypeKind::Namespace(ns) => {
                let name = surface.mod_name(id, &ns.name);
                let aliases = self.aliases.entry(name.clone()).or_default();
                for public in surface.names(id).iter().filter(|&p| p != "default") {
                    let alias = ts_gen_model::util::naming::to_snake_case(public);
                    if alias != name && !aliases.contains(&alias) {
                        aliases.push(alias);
                    }
                }
                let child = self.child(&name);
                js_namespace.push(surface.js_name(id, &ns.name).to_string());
                for &member in &ns.declarations {
                    for decl in surface.get(member) {
                        child.insert(member, decl, js_namespace.clone(), surface);
                    }
                }
            }
            _ => self.entries.push(ModEntry::Item(id, decl, js_namespace)),
        }
    }

    /// Generate this module's items. `path` is its `pub mod` path.
    fn generate(&self, path: &mut Vec<String>, cgctx: &CodegenContext) -> Vec<TokenStream> {
        let mut value_names =
            functions::ValueNames::new(self.entries.iter().filter_map(|entry| match entry {
                ModEntry::Item(_, decl, js_namespace) => Some((*decl, js_namespace.as_slice())),
                ModEntry::Mod(_) => None,
            }));
        // A child module's `use super::*` brings its parent's statics into
        // scope too.
        let outer_statics = cgctx.statics_in_scope.borrow().clone();
        cgctx
            .statics_in_scope
            .borrow_mut()
            .extend(value_names.statics().iter().cloned());
        let mut items = Vec::new();
        for entry in &self.entries {
            match entry {
                ModEntry::Item(id, decl, js_namespace) => {
                    cgctx.emit_path.replace(path.clone());
                    cgctx.current_decl.set(Some(*id));
                    items.extend(if js_namespace.is_empty() {
                        generate_declaration(*id, decl, cgctx, &mut value_names)
                    } else {
                        generate_ns_declaration(*id, decl, js_namespace, cgctx, &mut value_names)
                    });
                }
                ModEntry::Mod(name) => {
                    path.push(name.clone());
                    let members = self.children[name].generate(path, cgctx);
                    path.pop();
                    // One whose declarations all bind elsewhere: an alias
                    // read as its type.
                    if members.iter().all(TokenStream::is_empty) {
                        continue;
                    }
                    let ident = typemap::make_ident(name);
                    // Members name `js_sys` types, globals and the file's
                    // external aliases bare, exactly like top-level items.
                    items.push(quote! {
                        pub mod #ident {
                            #[allow(unused_imports)]
                            use super::*;
                            #(#members)*
                        }
                    });
                    // A module alias rather than `pub use`, which would also
                    // import a same-named function under the alias.
                    let aliases = self.aliases.get(name).into_iter().flatten();
                    for alias in aliases.filter(|a| !self.children.contains_key(*a)) {
                        let alias = typemap::make_ident(alias);
                        items.push(quote! {
                            pub mod #alias {
                                pub use super::#ident::*;
                            }
                        });
                    }
                }
            }
        }
        cgctx.statics_in_scope.replace(outer_statics);
        items
    }
}

/// Generate tokens for a declaration inside a namespace.
/// Adds `js_namespace` attribute to extern blocks so wasm_bindgen emits
/// the correct JS access (e.g., `WebAssembly.Module`).
fn generate_ns_declaration(
    id: ts_gen_model::context::TypeId,
    decl: &TypeDeclaration,
    js_namespace: &[String],
    cgctx: &CodegenContext,
    value_names: &mut functions::ValueNames,
) -> Option<TokenStream> {
    match &decl.kind {
        TypeKind::Class(c) => Some(classes::generate_class_with_js_namespace(
            c,
            &decl.module_context,
            js_namespace,
            Some(cgctx),
            decl.scope_id,
        )),
        TypeKind::Interface(i) => match classes::effective_classification(i, Some(cgctx)) {
            InterfaceClassification::ClassLike | InterfaceClassification::Unclassified => {
                Some(classes::generate_class_like_interface(
                    i,
                    &decl.module_context,
                    Some(cgctx),
                    js_namespace,
                    decl.scope_id,
                ))
            }
            InterfaceClassification::Dictionary => Some(classes::generate_dictionary_extern(
                i,
                &decl.module_context,
                Some(cgctx),
                js_namespace,
                decl.scope_id,
            )),
        },
        TypeKind::Function(f) => Some(functions::generate_function_with_js_namespace(
            f,
            &decl.module_context,
            js_namespace,
            Some(cgctx),
            decl.scope_id,
            value_names,
        )),
        TypeKind::StringEnum(e) => Some(
            ir_unit_enum(cgctx, id, &e.name, &[]).unwrap_or_else(|| enums::generate_string_enum(e)),
        ),
        TypeKind::NumericEnum(e) => Some(
            ir_unit_enum(cgctx, id, &e.name, js_namespace)
                .unwrap_or_else(|| enums::generate_numeric_enum(e, js_namespace)),
        ),
        TypeKind::DiscriminatedUnion(_) | TypeKind::TsEnum(_) => {
            unreachable!("not in a model built from the IR")
        }
        TypeKind::Variable(v) => Some(functions::generate_variable(
            v,
            &decl.module_context,
            Some(cgctx),
            &decl.doc,
            js_namespace,
            decl.scope_id,
            value_names,
        )),
        TypeKind::TypeAlias(alias) => Some(generate_type_alias(
            alias,
            cgctx,
            decl.scope_id,
            &decl.module_context,
        )),
        // Namespaces are `ModTree` children.
        TypeKind::Namespace(_) => None,
    }
}

#[cfg(test)]
mod tests {
    use super::{js_namespace_attr, split_unshared_views, UNSHARED_VIEW};
    use quote::{quote, ToTokens};

    /// The Rust of the IR `src` under `options`, without whitespace.
    fn rust(src: &str, options: &super::GenerateOptions) -> String {
        let ir = ts_gen_abi::text::parse(src).expect("the IR parses");
        let (rust, _) = super::generate_from_ir(ir, None, |_| {}, options).expect("generates");
        rust.split_whitespace().collect()
    }

    #[test]
    fn a_memberless_class_is_declared_wherever_it_stands() {
        let options = super::GenerateOptions::default();
        let last = rust("ir 1;\nmake(): Empty throws;\nclass Empty {}\n", &options);
        let first = rust("ir 1;\nclass Empty {}\nmake(): Empty throws;\n", &options);
        for out in [&last, &first] {
            assert!(out.contains("pubtypeEmpty;"), "{out}");
            assert!(out.contains("pubfnmake()->Empty;"), "{out}");
            assert!(!out.contains("JsValueasEmpty"), "{out}");
        }
        // One a lib has is that lib's type, and has no declaration.
        let lib = rust("ir 1;\nmake(): Date throws;\nclass Date {}\n", &options);
        assert!(
            lib.contains("pubfnmake()->Date;") && !lib.contains("pubtypeDate;"),
            "{lib}"
        );
        // As is each interface the producer knows by name.
        let names = [
            "ArrayBufferView",
            "ArrayLike",
            "AsyncGenerator",
            "AsyncIterable",
            "AsyncIterableIterator",
            "AsyncIterator",
            "Generator",
            "Iterable",
            "IterableIterator",
            "Iterator",
            "IteratorNext",
        ];
        let stub = |n: &&str| format!("interface {n}<T> {{}}\n");
        let stubs: String = names.iter().map(stub).collect();
        let out = rust(&format!("ir 1;\n{stubs}"), &options);
        for name in names {
            assert!(!out.contains(&format!("pubtype{name}")), "{name}: {out}");
        }
    }

    #[test]
    fn a_family_argument_written_in_place_reads_the_row_of_its_alias() {
        let src = r#"ir 1;
type TimeUnit = "hour" | "minute";
type Plural = "hour" | "minute" | "hours" | "minutes";
interface Rounding<U in (TimeUnit, Hour)> {
  type PluralU = match U { TimeUnit => "hour" | "minute" | "hours" | "minutes", Hour => "hour" | "hours" };
  @js(object)
  new();
  get unit(): PluralU?;
  set unit(value: PluralU);
}
interface Both extends Rounding<"hour" | "minute"> {
  @js(object)
  new();
}
enum Hour { @js("hour") Hour; }
"#;
        let options = super::GenerateOptions::default().experimental_generic_mono(true);
        let out = rust(src, &options);
        assert!(
            out.contains("implBothBuilder{pubfnunit(self,val:Plural)->Self{"),
            "{out}"
        );
    }

    #[test]
    fn a_union_is_its_alias_where_the_alias_is_emitted() {
        let src = r#"ir 1;
interface G { get backoff(): ("a" | "b")?; }
interface Reached { get x(): f64; }
module "m" {
  type Backoff = "a" | "b";
  type Other = Reached | str;
  run(b: Backoff) throws;
  export { Backoff, Other, run };
}
"#;
        // The globals alone: the alias is no part of the output, and
        // nothing is read of a declaration that isn't.
        let globals = rust(src, &super::GenerateOptions::default());
        assert!(
            globals.contains("pubfnbackoff(this:&G)->Option<AOrB>;"),
            "{globals}"
        );
        assert!(
            !globals.contains("Backoff") && !globals.contains("JsValueas"),
            "{globals}"
        );
        let exports = [super::ExportSpec::Module("m".into())]
            .into_iter()
            .collect();
        let module = rust(src, &super::GenerateOptions::default().exports(exports));
        assert!(module.contains("pubenumBackoff{"), "{module}");
    }

    #[test]
    fn a_factory_names_an_enum_another_shadows_by_its_name() {
        let src = r#"ir 1;
type Code = "a" | "b";
namespace Inner {
  type Code = "x" | "y";
  class Other {}
  interface Boxed {
    @js(object = { one = one })
    new(one: Other);
    @js(object = { one = one })
    new(one: Code);
    get one(): Other | Code;
    set one(value: Other);
    set one(value: Code);
  }
}
"#;
        let out = rust(src, &super::GenerateOptions::default());
        assert!(
            out.contains("pubfnset_one_with_code(this:&Boxed,val:Code);"),
            "{out}"
        );
        assert!(
            out.contains("pubfnnew_with_code(one:Code)->Boxed{"),
            "{out}"
        );
    }

    #[test]
    fn unshared_views_split_on_target_feature_atomics() {
        let mut file: syn::File = syn::parse2(quote! {
            pub mod inner {
                extern "C" {
                    #[wasm_bindgen(js_name = "keep")]
                    pub fn keep(#[wasm_bindgen(slice = #UNSHARED_VIEW)] data: &[u8], n: f64);
                    pub fn other(#[wasm_bindgen(slice = "view")] data: &[u8]);
                }
            }
        })
        .unwrap();
        split_unshared_views(&mut file.items);
        let expected: syn::File = syn::parse2(quote! {
            pub mod inner {
                extern "C" {
                    #[cfg(not(target_feature = "atomics"))]
                    #[wasm_bindgen(js_name = "keep")]
                    pub fn keep(#[wasm_bindgen(slice = "view")] data: &[u8], n: f64);
                    #[cfg(target_feature = "atomics")]
                    #[wasm_bindgen(js_name = "keep")]
                    pub fn keep(#[wasm_bindgen(slice = "copy")] data: &[u8], n: f64);
                    pub fn other(#[wasm_bindgen(slice = "view")] data: &[u8]);
                }
            }
        })
        .unwrap();
        assert_eq!(
            file.to_token_stream().to_string(),
            expected.to_token_stream().to_string()
        );
    }

    #[test]
    fn js_namespace_attr_spells_one_segment_bare_and_nested_as_an_array() {
        let attr = |path: &[&str]| {
            let path: Vec<String> = path.iter().map(|s| s.to_string()).collect();
            js_namespace_attr(&path).map(|t| t.to_string())
        };
        assert_eq!(attr(&[]), None);
        assert_eq!(
            attr(&["Outer"]).as_deref(),
            Some("js_namespace = \"Outer\"")
        );
        assert_eq!(
            attr(&["Outer", "Inner"]).as_deref(),
            Some("js_namespace = [\"Outer\" , \"Inner\"]")
        );
    }
}
