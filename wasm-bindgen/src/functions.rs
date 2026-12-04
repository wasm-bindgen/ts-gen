//! FunctionDecl / VariableDecl → free function and static bindings.

use proc_macro2::TokenStream;
use quote::quote;

use crate::signatures::{
    generate_callable_params, is_void_return, public_rust_name, render_generic_bounds,
    FunctionSignature, SignatureKind,
};
use crate::typemap::{to_return_type, to_syn_type, CodegenContext, TypePosition};
use std::collections::{HashMap, HashSet};
use ts_gen_model::scope::ScopeId;
use ts_gen_model::util::naming::{ident_chars, naming_priority, LocalScope, Suffix};

use ts_gen_model::context::TypeId;
use ts_gen_model::ir::{
    FunctionDecl, Member, ModuleContext, TypeDeclaration, TypeKind, VariableDecl,
};

/// Generate wasm_bindgen extern blocks for a free function.
///
/// Emits one extern block per [`FunctionSignature`] its IR overloads bind.
pub fn generate_function(
    decl: &FunctionDecl,
    ctx: &ModuleContext,
    cgctx: Option<&CodegenContext<'_>>,
    scope: ScopeId,
    value_names: &mut ValueNames,
) -> TokenStream {
    emit_function(decl, ctx, cgctx, &[], scope, value_names)
}

/// Generate wasm_bindgen extern blocks for a free function inside a namespace.
pub fn generate_function_with_js_namespace(
    decl: &FunctionDecl,
    ctx: &ModuleContext,
    js_namespace: &[String],
    cgctx: Option<&CodegenContext<'_>>,
    scope: ScopeId,
    value_names: &mut ValueNames,
) -> TokenStream {
    emit_function(decl, ctx, cgctx, js_namespace, scope, value_names)
}

fn emit_function(
    decl: &FunctionDecl,
    ctx: &ModuleContext,
    cgctx: Option<&CodegenContext<'_>>,
    js_namespace: &[String],
    scope: ScopeId,
    value_names: &mut ValueNames,
) -> TokenStream {
    let rust_name = value_names.take(
        &binding_key(ctx, js_namespace, &decl.js_name),
        public_rust_name(&ident_chars(&decl.name)),
    );
    let scopes: Vec<ScopeId> = std::iter::once(decl.body_scope)
        .chain(decl.overloads.iter().map(|o| o.body_scope))
        .collect();
    let callable = super::ir_callables::Callable {
        js_name: &decl.js_name,
        rust_name: Some(&rust_name),
        kind: SignatureKind::Function,
        module: ctx,
        scopes: &scopes,
        constructs: None,
    };
    let site = Some(super::ir_callables::Site {
        module: ctx.specifier(),
        path: js_namespace,
        form: super::ir_callables::Form::Function,
    });
    let sigs = super::ir_callables::build(&callable, site, &mut value_names.idents, cgctx);
    let twins = super::type_params::typed_twins(
        &callable,
        site,
        &sigs,
        &mut value_names.idents,
        cgctx,
        &|sig, anchor| {
            to_return_type(
                &sig.return_type,
                sig.catch,
                &sig.form,
                sig.js_string_return,
                sig.error_type.as_ref(),
                cgctx,
                sig.body_scope,
                ctx,
                super::typemap::ReturnAnchor {
                    base: anchor,
                    kind: super::typemap::ReturnAnchorKind::Callable,
                    parent: None,
                },
            )
            .to_string()
        },
    );

    let mut items: Vec<TokenStream> = sigs
        .iter()
        .chain(&twins)
        .map(|sig| generate_expanded_free_function(sig, ctx, cgctx, js_namespace, scope))
        .collect();
    // The `_typed` twins of a keyed function ([`super::keyed`]).
    let keyed = cgctx.and_then(|c| Some((c, c.keyed.as_ref()?)));
    if let (Some((cgctx, keyed)), true, true, None) = (
        keyed,
        twins.is_empty(),
        js_namespace.is_empty(),
        ctx.specifier(),
    ) {
        let own = |_: &syn::Ident| false;
        for sig in sigs.iter().filter(|sig| sig.literal.is_none()) {
            let binding =
                generate_expanded_free_function(sig, ctx, Some(cgctx), js_namespace, scope);
            let at = super::keyed::At {
                cgctx,
                scope: sig.body_scope,
                module: ctx,
            };
            let receiver = super::keyed::Receiver::Function;
            items.extend(keyed.twin(None, &sig.js_name, receiver, binding, &own, at));
        }
    }

    quote! { #(#items)* }
}

/// Generate a single extern block for one resolved free function signature.
fn generate_expanded_free_function(
    sig: &FunctionSignature,
    ctx: &ModuleContext,
    cgctx: Option<&CodegenContext<'_>>,
    js_namespace: &[String],
    _enclosing_scope: ScopeId,
) -> TokenStream {
    // Free-function type parameters live in `sig.body_scope`; use it
    // directly so `T` references lower to a bare ident.
    let scope = sig.body_scope;
    let rust_ident = super::typemap::make_ident(&sig.rust_name);
    let mut bounds = generic_bounds_for_function(sig, cgctx);
    let params = generate_callable_params(&sig.params, cgctx, scope, ctx, &mut bounds);
    let ret_ty = to_return_type(
        &sig.return_type,
        sig.catch,
        &sig.form,
        sig.js_string_return,
        sig.error_type.as_ref(),
        cgctx,
        scope,
        ctx,
        super::typemap::ReturnAnchor {
            base: &sig.rust_name,
            kind: super::typemap::ReturnAnchorKind::Callable,
            parent: None,
        },
    );
    let doc = super::doc_tokens(&sig.doc);
    let has_variadic = sig.params.last().is_some_and(|p| p.variadic);

    let mut wb_parts: Vec<TokenStream> = Vec::new();
    if has_variadic {
        wb_parts.push(quote! { variadic });
    }
    if sig.catch {
        wb_parts.push(quote! { catch });
    }
    if super::typemap::needs_js_name(&rust_ident, &sig.js_name) {
        let js_name = &sig.js_name;
        wb_parts.push(quote! { js_name = #js_name });
    }
    wb_parts.extend(super::js_namespace_attr(js_namespace));

    let wb_attr = if wb_parts.is_empty() {
        quote! {}
    } else {
        quote! { #[wasm_bindgen(#(#wb_parts),*)] }
    };

    let ret = if is_void_return(&sig.return_type) && !sig.catch {
        quote! {}
    } else {
        quote! { -> #ret_ty }
    };

    let async_kw = sig.is_async().then(|| quote! { async });

    let wb_extern_attr = CodegenContext::extern_attr(cgctx, ctx.specifier());

    let generics = render_generic_bounds(&bounds);

    let literal = super::inline_wrappers::literal_attr(sig);
    let buffer_read = super::inline_wrappers::buffer_result_attr(sig, cgctx);
    quote! {
        #wb_extern_attr
        extern "C" {
            #doc
            #literal
            #buffer_read
            #wb_attr
            pub #async_kw fn #rust_ident #generics (#params) #ret;
        }
    }
}

/// Generic-parameter declaration (`<T: ::wasm_bindgen::JsGeneric, …>`)
/// for a free function, or empty when no type parameters are
/// referenced. Walks the params + return type and consults the
/// signature's `body_scope` to pick out names that bind as
/// [`ts_gen_model::scope::Binding::TypeParam`].
fn generic_bounds_for_function(
    sig: &FunctionSignature,
    cgctx: Option<&CodegenContext<'_>>,
) -> Vec<TokenStream> {
    let Some(cgctx) = cgctx else {
        return Vec::new();
    };
    let mut names: Vec<String> = Vec::new();
    for p in &sig.params {
        super::signatures::collect_type_params(&p.type_ref, cgctx, sig.body_scope, &mut names);
    }
    super::signatures::collect_type_params(&sig.return_type, cgctx, sig.body_scope, &mut names);
    if names.is_empty() {
        return Vec::new();
    }
    let bounds = names
        .iter()
        .map(|n| CodegenContext::type_param_decl(Some(cgctx), n))
        .collect();
    super::classes::widen_async_return_param(bounds, Some(cgctx), sig)
}

/// The names wasm-bindgen's expansion of an import and the dictionary
/// helpers bind as parameters and locals, which a static in scope makes an
/// error at each (E0530). Renaming those can't help, so the static takes a
/// trailing underscore instead.
const BOUND_NAMES: &[&str] = &[
    "abi", "e", "idx", "inner", "js", "obj", "other", "s", "slice", "val", "value",
];

/// A value binding: its module specifier, JS namespace and JS name.
type BindingKey = (Option<String>, Vec<String>, String);

fn binding_key(ctx: &ModuleContext, js_namespace: &[String], js_name: &str) -> BindingKey {
    (
        ctx.specifier().map(str::to_string),
        js_namespace.to_vec(),
        js_name.to_string(),
    )
}

/// The names of the free functions and statics in one Rust module, which
/// share its value namespace.
///
/// `declare var` may be redeclared, including across input files, so a
/// repeated JS binding is emitted once. Distinct bindings that convert to
/// the same ident (`fooBar` / `FOO_BAR`, `ajax` / `$ajax`) are numbered
/// instead, claiming in [`naming_priority`] order so `ajax` keeps its name
/// whichever is declared first.
#[derive(Default)]
pub struct ValueNames {
    idents: LocalScope,
    bindings: HashSet<BindingKey>,
    names: HashMap<BindingKey, String>,
    statics: Vec<String>,
}

impl ValueNames {
    /// Name every function and static among `decls` up front. Each name
    /// stays reserved until its binding is emitted, so a derived `try_`
    /// name declared earlier can't take it.
    pub fn new<'d>(decls: impl IntoIterator<Item = (&'d TypeDeclaration, &'d [String])>) -> Self {
        let mut values: Vec<(BindingKey, String, u8, bool)> = decls
            .into_iter()
            .filter_map(|(decl, js_namespace)| {
                let (js_name, name, is_fn) = match &decl.kind {
                    TypeKind::Function(f) => (&f.js_name, &f.name, true),
                    TypeKind::Variable(v) => (&v.js_name, &v.name, false),
                    _ => return None,
                };
                let ident = ident_chars(name);
                let priority = naming_priority(js_name, &ident);
                let candidate = if is_fn {
                    public_rust_name(&ident)
                } else if BOUND_NAMES.contains(&ident.as_str()) {
                    format!("{ident}_")
                } else {
                    ident
                };
                Some((
                    binding_key(&decl.module_context, js_namespace, js_name),
                    candidate,
                    priority,
                    is_fn,
                ))
            })
            .collect();
        values.sort_by_key(|&(_, _, priority, _)| priority);
        let mut idents = LocalScope::default();
        let mut names = HashMap::new();
        let mut statics = Vec::new();
        for (key, candidate, _, is_fn) in values {
            names.entry(key).or_insert_with(|| {
                let name = idents.declare(&candidate, Suffix::Snake);
                idents.reserve(name.clone());
                if !is_fn {
                    statics.push(name.clone());
                }
                name
            });
        }
        Self {
            idents,
            bindings: HashSet::new(),
            names,
            statics,
        }
    }

    /// The names of the module's statics.
    pub fn statics(&self) -> &[String] {
        &self.statics
    }

    /// The name chosen for `key`, freed for its binding to declare.
    fn take(&mut self, key: &BindingKey, fallback: String) -> String {
        match self.names.get(key) {
            Some(name) => {
                self.idents.unreserve(name);
                name.clone()
            }
            None => fallback,
        }
    }
}

/// Generate a wasm_bindgen extern block for a global constant/variable.
pub fn generate_variable(
    decl: &VariableDecl,
    ctx: &ModuleContext,
    cgctx: Option<&CodegenContext<'_>>,
    doc: &Option<String>,
    js_namespace: &[String],
    scope: ScopeId,
    value_names: &mut ValueNames,
) -> TokenStream {
    let binding = binding_key(ctx, js_namespace, &decl.js_name);
    if !value_names.bindings.insert(binding.clone()) {
        return TokenStream::new();
    }
    let site = super::ir_callables::Site {
        module: ctx.specifier(),
        path: js_namespace,
        form: super::ir_callables::Form::Variable,
    };
    if let Some(cgctx) = cgctx {
        // Construct signatures the IR leaves out aren't bound, whether
        // the rest are constructors or the variable is a value.
        if !decl.constructs.is_empty() {
            super::ir_callables::reported(cgctx, &site, &decl.js_name);
        }
        if let Some(targets) = construct_targets(decl, js_namespace, cgctx) {
            return generate_constructs(decl, &targets, ctx, cgctx, js_namespace);
        }
    }
    let base = value_names.take(&binding, ident_chars(&decl.name));
    let rust_name = value_names.idents.declare(&base, Suffix::Snake);
    let rust_ident = super::typemap::make_ident(&rust_name);
    let type_ref = match super::ir_callables::accessor(cgctx, Some(site), &decl.js_name, scope) {
        Some(t) => t,
        None if super::ir_callables::unread(cgctx, Some(site), &decl.js_name, scope) => {
            return TokenStream::new();
        }
        None => decl.type_ref.clone(),
    };
    let ty = to_syn_type(&type_ref, TypePosition::RETURN, cgctx, scope, ctx);
    let doc = super::doc_tokens(doc);

    let mut wb_parts: Vec<TokenStream> = vec![quote! { thread_local_v2 }];
    if super::typemap::needs_js_name(&rust_ident, &decl.js_name) {
        let js_name = &decl.js_name;
        wb_parts.push(quote! { js_name = #js_name });
    }
    wb_parts.extend(super::js_namespace_attr(js_namespace));

    let wb_attr = quote! { #[wasm_bindgen(#(#wb_parts),*)] };

    let wb_extern_attr = CodegenContext::extern_attr(cgctx, ctx.specifier());

    // Statics keep the JS binding's casing (`caches`, not `CACHES`), so
    // the lint is allowed per item; wasm-bindgen applies the attribute
    // to the expanded static.
    quote! {
        #wb_extern_attr
        extern "C" {
            #doc
            #[allow(non_upper_case_globals)]
            #wb_attr
            pub static #rust_ident: #ty;
        }
    }
}

/// The types `decl`'s construct signatures construct, claimed, when they
/// bind as constructors of them, with each one's Rust name. The IR names a
/// type's constructor through the variable (`@js(new = Wrap2) new
/// wrap2(...)`), or the variable where a member of the type is already
/// `new`. Without the IR, each must be a local extern type with no `new` of
/// its own, as a class constructor, a dictionary builder, a member named
/// `new` or another variable's constructor would collide with it.
/// Otherwise the variable binds as a value.
fn construct_targets(
    decl: &VariableDecl,
    js_namespace: &[String],
    cgctx: &CodegenContext<'_>,
) -> Option<Vec<(TypeId, String)>> {
    let value: Vec<&str> = js_namespace
        .iter()
        .map(String::as_str)
        .chain([decl.js_name.as_str()])
        .collect();
    let value = value.join(".");
    let mut targets = Vec::new();
    for construct in &decl.constructs {
        let ts_gen_model::ir::TypeRef::Reference { segments, .. } = &construct.return_type else {
            return None;
        };
        let id = cgctx
            .gctx
            .resolve_path(construct.body_scope, &segments.join("."))
            .filter(|id| cgctx.local_type_ids.contains(id))?;
        let (members, dictionary) = match &cgctx.gctx.get_type(id).kind {
            TypeKind::Class(c) => (&c.members, false),
            TypeKind::Interface(i) => (
                &i.members,
                i.classification == ts_gen_model::ir::InterfaceClassification::Dictionary,
            ),
            _ => return None,
        };
        let new = members.iter().any(member_is_new);
        let name = match cgctx.ir.as_ref() {
            Some(ir) => match ir.value_constructor(id, &value)? {
                Some(name) => name.to_string(),
                None if new => ts_gen_model::util::naming::to_snake_case(&decl.js_name),
                None => "new".to_string(),
            },
            None if dictionary || new || cgctx.constructed.borrow().contains(&id) => return None,
            None => "new".to_string(),
        };
        targets.push((id, name));
    }
    if targets.is_empty() {
        return None;
    }
    cgctx
        .constructed
        .borrow_mut()
        .extend(targets.iter().map(|(id, _)| *id));
    Some(targets)
}

fn member_is_new(member: &Member) -> bool {
    let js_name = match member {
        Member::Constructor(_) => return true,
        Member::Getter(m) => &m.js_name,
        Member::StaticGetter(m) => &m.js_name,
        Member::Method(m) => &m.js_name,
        Member::StaticMethod(m) => &m.js_name,
        _ => return false,
    };
    ts_gen_model::util::naming::to_snake_case(js_name) == "new"
}

/// A constructor-shaped variable whose name a type alias takes as the type
/// binds its construct signatures as constructors of the types they return,
/// `new`ing the variable: `RpcStub::new(&value)` is `new RpcStub(value)`
/// returning the `Rpc.Stub<T>` the alias names.
fn generate_constructs(
    decl: &VariableDecl,
    targets: &[(TypeId, String)],
    ctx: &ModuleContext,
    cgctx: &CodegenContext<'_>,
    js_namespace: &[String],
) -> TokenStream {
    let js_class = &decl.js_name;
    // Overloads constructing the same type are named together, as
    // `new_with_*`, like a class's constructors, and names are taken per
    // type, whose impl they go on.
    let mut groups: Vec<(&FunctionDecl, &(TypeId, String), Vec<ScopeId>)> = Vec::new();
    for (construct, target) in decl.constructs.iter().zip(targets) {
        let same = |first: &FunctionDecl| {
            first.return_type == construct.return_type
                && first
                    .type_params
                    .iter()
                    .map(|tp| &tp.name)
                    .eq(construct.type_params.iter().map(|tp| &tp.name))
        };
        match groups.iter_mut().find(|(first, _, _)| same(first)) {
            Some((_, _, scopes)) => scopes.push(construct.body_scope),
            None => groups.push((construct, target, vec![construct.body_scope])),
        }
    }
    let mut names: HashMap<TypeId, LocalScope> = HashMap::new();
    let mut items = Vec::new();
    for (first, (target, name), scopes) in &groups {
        let site = cgctx.ir.as_ref().and_then(|ir| ir.location(*target));
        let sigs = super::ir_callables::build(
            &super::ir_callables::Callable {
                js_name: js_class,
                rust_name: (name != "new").then_some(name.as_str()),
                kind: SignatureKind::Constructor,
                module: ctx,
                scopes,
                // The IR's `new` has no result: the instantiation the
                // construct signature returns.
                constructs: Some(&first.return_type),
            },
            site.map(|loc| super::ir_callables::Site {
                module: loc.module.as_deref(),
                path: &loc.path,
                form: super::ir_callables::Form::Value,
            }),
            names.entry(*target).or_default(),
            Some(cgctx),
        );
        for sig in &sigs {
            let scope = sig.body_scope;
            let rust_ident = super::typemap::make_ident(&sig.rust_name);
            let mut bounds = generic_bounds_for_function(sig, Some(cgctx));
            let params =
                generate_callable_params(&sig.params, Some(cgctx), scope, ctx, &mut bounds);
            let ret = to_return_type(
                &sig.return_type,
                sig.catch,
                &sig.form,
                sig.js_string_return,
                sig.error_type.as_ref(),
                Some(cgctx),
                scope,
                ctx,
                super::typemap::ReturnAnchor {
                    base: &sig.rust_name,
                    kind: super::typemap::ReturnAnchorKind::Callable,
                    parent: None,
                },
            );
            let mut wb_parts = vec![quote! { constructor }, quote! { js_class = #js_class }];
            wb_parts.extend(super::js_namespace_attr(js_namespace));
            if sig.catch {
                wb_parts.push(quote! { catch });
            }
            if sig.rust_name != "new" {
                wb_parts.push(quote! { js_name = #js_class });
            }
            let doc = super::doc_tokens(&sig.doc);
            let generics = render_generic_bounds(&bounds);
            let wb_extern_attr = CodegenContext::extern_attr(Some(cgctx), ctx.specifier());
            items.push(quote! {
                #wb_extern_attr
                extern "C" {
                    #doc
                    #[wasm_bindgen(#(#wb_parts),*)]
                    pub fn #rust_ident #generics (#params) -> #ret;
                }
            });
        }
    }
    quote! { #(#items)* }
}
