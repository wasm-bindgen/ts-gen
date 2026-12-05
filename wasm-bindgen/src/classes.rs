//! ClassDecl / ClassLike InterfaceDecl → wasm_bindgen `extern "C"` block generation.
//!
//! Generates the standard pattern seen in worker-sys:
//!
//! ```rust,ignore
//! #[wasm_bindgen]
//! extern "C" {
//!     #[wasm_bindgen(extends = js_sys::Object, js_name = "MyClass")]
//!     #[derive(Debug, Clone, PartialEq, Eq)]
//!     pub type MyClass;
//!
//!     #[wasm_bindgen(constructor, catch)]
//!     pub fn new(arg: &str) -> Result<MyClass, JsValue>;
//!
//!     #[wasm_bindgen(method, getter)]
//!     pub fn name(this: &MyClass) -> String;
//!
//!     #[wasm_bindgen(method, js_name = "doThing")]
//!     pub fn do_thing(this: &MyClass, x: f64);
//! }
//! ```

use std::collections::HashSet;

use proc_macro2::TokenStream;
use quote::quote;

use std::collections::HashMap;

use crate::signatures::PromiseForm;
use crate::signatures::{
    generate_callable_params, generate_dictionary_params, is_void_return, public_rust_name,
    render_generic_bounds, ConcreteParam, DictionaryParams, FunctionSignature, SignatureKind,
};
use crate::typemap::{to_return_type, CodegenContext, TypePosition};
use ts_gen_model::ir::{
    ClassDecl, GetterMember, InterfaceClassification, InterfaceDecl, Member, MethodMember,
    ModuleContext, SetterMember, StaticGetterMember, StaticMethodMember, StaticSetterMember,
    TypeKind, TypeRef,
};
use ts_gen_model::scope::ScopeId;
use ts_gen_model::util::naming::{naming_priority, to_snake_case, LocalScope, Suffix};

/// Configuration for generating a class-like extern block.
pub(crate) struct ClassConfig<'a> {
    /// Rust type name.
    rust_name: String,
    /// JS class name (for `js_name` / `js_class` attributes).
    js_name: String,
    /// The `extends` parents (wasm_bindgen supports chained `extends = ...`).
    extends: Vec<TokenStream>,
    /// Module specifier for `#[wasm_bindgen(module = "...")]`.
    module: Option<std::rc::Rc<str>>,
    /// JS namespace path (e.g., `["WebAssembly"]`) for types inside a
    /// namespace, outermost first; empty at the top level.
    js_namespace: Vec<String>,
    /// Whether a JS constructor of this name exists at runtime, so
    /// `instanceof` can test for it: true for a class (including one merged
    /// from an interface and its `declare var`), false for an interface,
    /// which only describes a shape.
    runtime_class: bool,
    /// Members to generate.
    members: Vec<Member>,
    /// See [`member_names`].
    member_names: MemberNames,
    /// Type parameters declared on the type itself (`<T, U, …>`).
    /// Rendered as `<T: JsGeneric, …>` on the `pub type` decl and
    /// propagated to every `this: &Type<T, …>` reference inside the
    /// extern block.
    type_params: Vec<ts_gen_model::ir::TypeParam>,
    /// Codegen context for type resolution.
    cgctx: Option<&'a CodegenContext<'a>>,
    /// Scope for type reference resolution. For class-like configs
    /// this is the type's body scope (holds its `<T, …>`).
    scope: ScopeId,
}

/// Whether instantiation `r` passes `param` on as its first argument.
fn passes(r: &ts_gen_abi::ir::TypeRef, param: &str) -> bool {
    matches!(r.args.first(), Some(ts_gen_abi::ir::Type::Named(n)) if n.path.segments == [param])
}

/// Where the IR declares the members of the class being emitted, when it
/// is the declaration `config` describes.
fn ir_site<'a>(
    config: &'a ClassConfig<'_>,
    form: super::ir_callables::Form,
) -> Option<super::ir_callables::Site<'a>> {
    let cgctx = config.cgctx?;
    let ir = cgctx.ir.as_ref()?;
    let loc = ir.location(cgctx.current_decl.get()?)?;
    ir.exports_as(loc, &config.js_name)
        .then(|| super::ir_callables::Site {
            module: loc.module.as_deref(),
            path: &loc.path,
            form,
        })
}

/// What a member base names; instance and static members of the same JS
/// name are distinct members of one extern block.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum MemberKind {
    Property,
    StaticProperty,
    Method,
    StaticMethod,
}

type MemberKey = (MemberKind, String);

/// The names a type's members are emitted under; see [`member_names`].
#[derive(Default, Clone)]
struct MemberNames {
    /// The snake_case base of each property and method: a method's and a
    /// getter's own name, and a dictionary's factory parameter.
    bases: HashMap<MemberKey, String>,
    /// The `set_` name of each property that has a setter, which a
    /// dictionary's builder method follows.
    setters: HashMap<MemberKey, String>,
    /// The base a property named like a generated name had before taking
    /// its trailing underscore, which its other names derive from.
    stems: HashMap<MemberKey, String>,
}

/// Name a type's properties and methods up front.
///
/// A property's getter, `set_` setter, and a dictionary's factory parameter
/// and builder method are named in separate passes, so names that convert
/// alike (`data` / `$data`, `fooBar` / `foo_bar`) are made distinct here,
/// once. Declared names claim first, instance members before statics and
/// each in [`naming_priority`] order after the constructor's `new`, then
/// the setters' derived names: `set_` plus the
/// property's base (`$data` → `data_2` / `set_data_2`), numbered on its own
/// when a declared name already has it (`setFoo()` keeps `set_foo` and
/// property `foo`'s setter becomes `set_foo_2`).
///
/// A property named like one of the type's `generated` names (`new`) can
/// only clash with that one name, so it takes a trailing underscore instead
/// (`new_`, still `set_new`). A method's names (`try_new`, `new_with_x`) can
/// clash more than once, so it's numbered.
///
/// A static named like an instance member takes `_static`, MDN's spelling
/// for the clash (`Response.json` → `json_static`, `response.json()` →
/// `json`).
fn member_names(members: &[Member], generated: &[&str]) -> MemberNames {
    let mut keyed: Vec<(MemberKind, &str)> = members
        .iter()
        .filter_map(|member| {
            Some(match member {
                Member::Getter(GetterMember { js_name, .. })
                | Member::Setter(SetterMember { js_name, .. }) => (MemberKind::Property, js_name),
                Member::StaticGetter(StaticGetterMember { js_name, .. })
                | Member::StaticSetter(StaticSetterMember { js_name, .. }) => {
                    (MemberKind::StaticProperty, js_name)
                }
                Member::Method(MethodMember { js_name, .. }) => (MemberKind::Method, js_name),
                Member::StaticMethod(StaticMethodMember { js_name, .. }) => {
                    (MemberKind::StaticMethod, js_name)
                }
                _ => return None,
            })
        })
        .map(|(kind, js_name)| (kind, js_name.as_str()))
        .collect();
    let is_static =
        |kind: &MemberKind| matches!(kind, MemberKind::StaticProperty | MemberKind::StaticMethod);
    keyed.sort_by_key(|(kind, js_name)| {
        (
            is_static(kind),
            naming_priority(js_name, &member_snake(js_name)),
        )
    });

    let mut scope = LocalScope::default();
    for name in generated {
        scope.claim(*name);
    }
    let mut names = MemberNames::default();
    let mut instance = HashSet::new();
    for (kind, js_name) in &keyed {
        let key = (*kind, js_name.to_string());
        if names.bases.contains_key(&key) {
            continue;
        }
        let mut snake = member_snake(js_name);
        if !is_static(kind) {
            instance.insert(snake.clone());
        } else if instance.contains(&snake) {
            snake.push_str("_static");
        }
        let is_property = matches!(kind, MemberKind::Property | MemberKind::StaticProperty);
        let base = if is_property && generated.contains(&public_rust_name(&snake).as_str()) {
            names.stems.insert(key.clone(), snake.clone());
            scope.declare(&format!("{snake}_"), Suffix::Snake)
        } else {
            scope.declare(&snake, Suffix::Snake)
        };
        // A keyword is declared under its public spelling (`type_`).
        scope.claim(public_rust_name(&base));
        names.bases.insert(key, base);
    }
    // Every setter that can keep `set_<base>` does before any is numbered,
    // so `set_data_2` can't go to `data`'s setter while `data_2` has one.
    let mut numbered = Vec::new();
    for member in members {
        let key = match member {
            Member::Setter(SetterMember { js_name, .. }) => (MemberKind::Property, js_name),
            Member::StaticSetter(StaticSetterMember { js_name, .. }) => {
                (MemberKind::StaticProperty, js_name)
            }
            _ => continue,
        };
        let key = (key.0, key.1.clone());
        if names.setters.contains_key(&key) || numbered.contains(&key) {
            continue;
        }
        let setter = format!("set_{}", names.stem(&key));
        if scope.claim(setter.clone()) {
            names.setters.insert(key, setter);
        } else {
            numbered.push(key);
        }
    }
    for key in numbered {
        let setter = scope.declare(&format!("set_{}", names.stem(&key)), Suffix::Snake);
        names.setters.insert(key, setter);
    }
    names
}

impl MemberNames {
    /// The base `key`'s derived names follow; see [`Self::stems`].
    fn stem(&self, key: &MemberKey) -> &str {
        self.stems.get(key).unwrap_or(&self.bases[key])
    }
}

/// The names a type's generated API takes; see [`member_names`].
fn generated_names(members: &[Member], dictionary: bool) -> &'static [&'static str] {
    if dictionary {
        &["new", "builder", "build"]
    } else if members.iter().any(|m| matches!(m, Member::Constructor(_))) {
        &["new"]
    } else {
        &[]
    }
}

fn member_snake(js_name: &str) -> String {
    super::signatures::base_rust_name(js_name, SignatureKind::Method)
}

impl ClassConfig<'_> {
    /// The base a member is named from; see [`member_names`].
    fn member_base(&self, kind: MemberKind, js_name: &str) -> String {
        self.member_names
            .bases
            .get(&(kind, js_name.to_string()))
            .cloned()
            .unwrap_or_else(|| member_snake(js_name))
    }

    /// A property's setter name; see [`member_names`].
    fn setter_name(&self, kind: MemberKind, js_name: &str) -> String {
        self.member_names
            .setters
            .get(&(kind, js_name.to_string()))
            .cloned()
            .unwrap_or_else(|| format!("set_{}", self.member_base(kind, js_name)))
    }

    /// The base a member's derived names follow; see [`MemberNames::stems`].
    fn member_stem(&self, kind: MemberKind, js_name: &str) -> String {
        let key = (kind, js_name.to_string());
        match self.member_names.stems.get(&key) {
            Some(stem) => stem.clone(),
            None => self.member_base(kind, js_name),
        }
    }

    /// An extern block's names with every member's own names reserved, so
    /// emitting members in declaration order still gives each the name
    /// [`member_names`] chose.
    fn reserved_names(&self) -> LocalScope {
        let mut names = LocalScope::default();
        for base in self.member_names.bases.values() {
            names.reserve(base.clone());
            names.reserve(public_rust_name(base));
        }
        for setter in self.member_names.setters.values() {
            names.reserve(setter.clone());
        }
        names
    }
}

const ITERATOR: &str = "[Symbol.iterator]";

/// The `[Symbol.iterator]()` methods of the blocks declaring the type whose
/// body scope is `body`, which the parser keeps out of its members.
fn iterator_members(
    js_name: &str,
    body: ScopeId,
    cgctx: Option<&CodegenContext<'_>>,
) -> Vec<Member> {
    let Some(c) = cgctx else {
        return Vec::new();
    };
    let scopes = &c.gctx.scopes;
    let Some(id) = scopes
        .get(body)
        .parent
        .and_then(|declared| c.gctx.resolve_path(declared, js_name))
    else {
        return Vec::new();
    };
    let mut found: Vec<(ScopeId, ts_gen_model::ir::MethodMember)> = scopes
        .symbol_members(js_name)
        .filter(|(s, _)| c.gctx.resolve_path(*s, js_name) == Some(id))
        .filter_map(|(s, m)| match m {
            Member::Method(m) if m.js_name == ITERATOR => Some((s, m.clone())),
            _ => None,
        })
        .collect();
    found.sort_by_key(|(s, _)| *s);
    found
        .into_iter()
        .map(|(_, mut m)| {
            m.name = "iterator".to_string();
            Member::Method(m)
        })
        .collect()
}

impl<'a> ClassConfig<'a> {
    fn from_class(
        decl: &ClassDecl,
        ctx: &ModuleContext,
        cgctx: Option<&'a CodegenContext>,
        _enclosing_scope: ScopeId,
    ) -> Self {
        // The class's body scope (holding its `<T, …>`) is the right
        // scope to thread through name resolution everywhere inside
        // its extern block.
        let scope = decl.body_scope;
        let extends = extends_list(decl.extends.as_slice(), cgctx, ctx);
        let module = match ctx {
            ModuleContext::Module(m) => Some(m.clone()),
            ModuleContext::Global => None,
        };

        let mut members = decl.members.clone();
        members.extend(iterator_members(&decl.js_name, scope, cgctx));
        ClassConfig {
            rust_name: decl.name.clone(),
            js_name: decl.js_name.clone(),
            extends,
            module,
            js_namespace: Vec::new(),
            runtime_class: true,
            member_names: member_names(&members, generated_names(&members, false)),
            members,
            type_params: decl.type_params.clone(),
            cgctx,
            scope,
        }
    }

    fn from_interface(
        decl: &InterfaceDecl,
        ctx: &ModuleContext,
        cgctx: Option<&'a CodegenContext>,
        _enclosing_scope: ScopeId,
        dictionary: bool,
    ) -> Self {
        let scope = decl.body_scope;
        let extends = extends_list(&decl.extends, cgctx, ctx);
        let module = match ctx {
            ModuleContext::Module(m) => Some(m.clone()),
            ModuleContext::Global => None,
        };

        let inherited = inherited_members(&decl.extends, cgctx);
        let mut members = inherit_into(inherited.beyond_first, &decl.members);
        members.extend(iterator_members(&decl.js_name, scope, cgctx));
        ClassConfig {
            rust_name: decl.name.clone(),
            js_name: decl.js_name.clone(),
            extends,
            module,
            js_namespace: Vec::new(),
            runtime_class: false,
            member_names: member_names(&members, generated_names(&members, dictionary)),
            members,
            type_params: decl.type_params.clone(),
            cgctx,
            scope,
        }
    }

    /// The config with the first parent chain's members merged in as well,
    /// for building the dictionary factory: wasm-bindgen derefs to the
    /// first parent so its accessors are not re-declared, but the factory
    /// has to set its fields.
    fn with_first_parent_members(&self, decl: &InterfaceDecl) -> Self {
        let inherited = inherited_members(&decl.extends, self.cgctx);
        let members = inherit_into(inherited.first_chain, &self.members);
        ClassConfig {
            rust_name: self.rust_name.clone(),
            js_name: self.js_name.clone(),
            extends: self.extends.clone(),
            module: self.module.clone(),
            js_namespace: self.js_namespace.clone(),
            runtime_class: self.runtime_class,
            members,
            member_names: self.member_names.clone(),
            type_params: self.type_params.clone(),
            cgctx: self.cgctx,
            scope: self.scope,
        }
    }

    /// The `_typed` twins of `plain`, the bindings of `callable`.
    fn typed_twins(
        &self,
        callable: &super::ir_callables::Callable<'_>,
        form: super::ir_callables::Form,
        plain: &[FunctionSignature],
        names: &mut LocalScope,
    ) -> Vec<FunctionSignature> {
        let module = self.from_module();
        super::type_params::typed_twins(
            callable,
            ir_site(self, form),
            plain,
            names,
            self.cgctx,
            &|sig| {
                to_return_type(
                    &sig.return_type,
                    sig.catch,
                    &sig.form,
                    sig.js_string_return,
                    sig.error_type.as_ref(),
                    self.cgctx,
                    sig.body_scope,
                    &module,
                )
                .to_string()
            },
        )
    }

    /// Where the IR declares this type, when it is the declaration being
    /// emitted.
    fn ir_location(&self) -> Option<&'a ts_gen_abi::resolve::Location> {
        let cgctx = self.cgctx?;
        let loc = cgctx.ir.as_ref()?.location(cgctx.current_decl.get()?)?;
        (loc.path.last()? == &self.js_name).then_some(loc)
    }

    /// Under mono, the family trait bounding this type's literal-only
    /// parameter; see [`super::families`].
    fn bounded(&self) -> Option<&'a super::families::Bounded> {
        let cgctx = self.cgctx.filter(|c| c.experimental_generic_mono)?;
        cgctx.ir.as_ref()?.families.bounded.get(self.ir_location()?)
    }

    /// The Rust type of an IR enum named in this type's container.
    fn ir_enum(&self, t: &ts_gen_abi::ir::Type) -> Option<TypeRef> {
        let cgctx = self.cgctx?;
        cgctx.ir.as_ref()?.enum_type(
            cgctx,
            t,
            self.ir_location()?,
            self.scope,
            &self.from_module(),
        )
    }

    /// An argument of an IR instantiation: this type's own parameter, or
    /// an enum.
    fn ir_arg(&self, t: &ts_gen_abi::ir::Type) -> Option<TypeRef> {
        match t {
            ts_gen_abi::ir::Type::Named(r)
                if r.args.is_empty()
                    && r.path.segments.len() == 1
                    && self
                        .type_params
                        .iter()
                        .any(|p| p.name == r.path.segments[0]) =>
            {
                Some(TypeRef::ident(r.path.segments[0].clone()))
            }
            t => self.ir_enum(t),
        }
    }

    /// Under mono, the instantiation of a family member that is the first
    /// parent: wasm-bindgen builds only the first parent from a `JsValue`,
    /// so it's spelled `extends = Parent::<Arg>, no_deref` beside
    /// `Object`, with a hand-written `Deref`.
    fn first_instance(&self) -> Option<TypeRef> {
        let cgctx = self.cgctx.filter(|c| c.experimental_generic_mono)?;
        let (_, r) = cgctx
            .ir
            .as_ref()?
            .families
            .instances
            .get(self.ir_location()?)?;
        let generic_args = r
            .args
            .iter()
            .map(|a| self.ir_arg(a))
            .collect::<Option<Vec<_>>>()?;
        Some(TypeRef::Reference {
            segments: super::ir_types::ts_segments(&r.path),
            generic_args,
        })
    }

    /// The `Deref` to [`ClassConfig::first_instance`].
    fn instance_deref(&self) -> TokenStream {
        let Some(target) = self.first_instance() else {
            return quote! {};
        };
        let target = super::typemap::to_syn_type(
            &target,
            TypePosition::RETURN,
            self.cgctx,
            self.scope,
            &self.from_module(),
        );
        let ident = super::typemap::make_ident(&self.effective_rust_name());
        let args = self.type_generics_args();
        let generics = self.type_generics_args();
        quote! {
            impl #generics ::core::ops::Deref for #ident #args {
                type Target = #target;
                fn deref(&self) -> &#target {
                    JsCast::unchecked_ref(self)
                }
            }
        }
    }

    /// An inherited accessor's type: as the parent declares it where it
    /// doesn't read the family parameter, else its associated type, or the
    /// parameter itself, at this type's first parent instantiation: read through
    /// this type's own parameter where it passes it on, else the row of
    /// the argument it passes, or the argument.
    fn inherited_assoc(
        &self,
        js_name: &str,
        form: super::ir_callables::Form,
        scope: ScopeId,
        plain: bool,
    ) -> Option<TypeRef> {
        let cgctx = self.cgctx.filter(|c| c.experimental_generic_mono)?;
        let ir = cgctx.ir.as_ref()?;
        let loc = self.ir_location()?;
        let (parent, r) = ir
            .families
            .instances
            .get(loc)
            .or_else(|| ir.families.inherited.get(loc))?;
        let mut parent = parent;
        // Up through each parent passing the parameter on, to the one
        // declaring the accessor.
        let (theirs, t) = loop {
            let theirs = ir.families.bounded.get(parent)?;
            let site = super::ir_callables::Site {
                module: parent.module.as_deref(),
                path: &parent.path,
                form,
            };
            if let Some(t) = ir.accessor(cgctx.gctx, &site, js_name, scope) {
                break (theirs, t);
            }
            let (grand, r) = ir.families.instances.get(parent)?;
            if !passes(r, &theirs.param) {
                return None;
            }
            parent = grand;
        };
        // One that doesn't read the parameter, as the parent declares it.
        let param = |t: &TypeRef| matches!(t, TypeRef::Reference { segments, .. } if segments[0] == theirs.param);
        if !super::ir_callables::mentions(&t, &param) {
            return plain.then_some(t);
        }
        let TypeRef::Reference { segments, .. } = t else {
            return None;
        };
        // The parameter itself is the argument.
        if *segments == [theirs.param.clone()] {
            return match self.bounded() {
                Some(b) if passes(r, &b.param) => Some(TypeRef::ident(b.param.clone())),
                _ => self.ir_arg(r.args.first()?),
            };
        }
        let [param, assoc] = segments.as_slice() else {
            return None;
        };
        if *param != theirs.param {
            return None;
        }
        match self.bounded() {
            Some(b) if passes(r, &b.param) => Some(TypeRef::Reference {
                segments: vec![b.param.clone(), assoc.clone()],
                generic_args: Vec::new(),
            }),
            _ => {
                let (row, owner) = ir.families.row(&theirs.trait_name, assoc, loc)?;
                ir.enum_type(cgctx, row, owner, self.scope, &self.from_module())
            }
        }
    }

    /// Whether `t` reads an associated type of the family parameter.
    fn reads_assoc(&self, t: &TypeRef) -> bool {
        let Some(b) = self.bounded() else {
            return false;
        };
        match t {
            TypeRef::Reference { segments, .. } if segments.len() == 2 => segments[0] == b.param,
            TypeRef::Union(u) => u.members().iter().any(|m| self.reads_assoc(m)),
            _ => false,
        }
    }

    /// The traits of associated types this type introduces, with an impl
    /// per argument.
    fn family_traits(&self) -> TokenStream {
        let (Some(cgctx), Some(loc)) = (self.cgctx, self.ir_location()) else {
            return quote! {};
        };
        let Some(ir) = cgctx
            .ir
            .as_ref()
            .filter(|_| cgctx.experimental_generic_mono)
        else {
            return quote! {};
        };
        let lower = |t: &TypeRef| {
            super::typemap::to_syn_type(
                t,
                TypePosition::RETURN,
                self.cgctx,
                self.scope,
                &self.from_module(),
            )
        };
        let abi = quote! {
            ::wasm_bindgen::convert::IntoWasmAbi
                + ::wasm_bindgen::convert::FromWasmAbi
                + ::wasm_bindgen::convert::OptionIntoWasmAbi
                + ::wasm_bindgen::convert::OptionFromWasmAbi
        };
        let mut out = Vec::new();
        for t in ir.families.traits_at(loc) {
            let name = super::typemap::make_ident(&t.name);
            let parent = t.parent.as_ref().map(|p| {
                let p = super::typemap::make_ident(p);
                quote! { : #p }
            });
            let assoc = t.assoc.iter().map(|a| {
                let a = super::typemap::make_ident(a);
                quote! { type #a: #abi; }
            });
            out.push(quote! {
                pub trait #name #parent {
                    #(#assoc)*
                }
            });
            // An argument written as the union an alias declares is the
            // alias's enum, which another argument may name.
            let mut implemented = Vec::new();
            for (arg, rows) in &t.impls {
                let Some(arg) = self.ir_enum(arg) else {
                    continue;
                };
                let arg = lower(&arg);
                if implemented.contains(&arg.to_string()) {
                    continue;
                }
                implemented.push(arg.to_string());
                let rows: Option<Vec<TokenStream>> = rows
                    .iter()
                    .map(|(a, row)| {
                        let row = lower(&self.ir_enum(row)?);
                        let a = super::typemap::make_ident(a);
                        Some(quote! { type #a = #row; })
                    })
                    .collect();
                let Some(rows) = rows else {
                    continue;
                };
                out.push(quote! {
                    impl #name for #arg {
                        #(#rows)*
                    }
                });
            }
        }
        quote! { #(#out)* }
    }

    /// Tokens for the type-level generic declaration
    /// (`<T: ::wasm_bindgen::JsGeneric, …>`) or empty when the type
    /// has no parameters.
    fn type_generics_decl(&self) -> TokenStream {
        render_generic_bounds(&self.type_param_bounds())
    }

    /// The builder struct's declaration, which leaves a family trait bound
    /// to the impls.
    fn struct_generics_decl(&self) -> TokenStream {
        let bounds: Vec<TokenStream> = self
            .type_params
            .iter()
            .map(|tp| CodegenContext::type_param_decl(self.cgctx, &tp.name))
            .collect();
        render_generic_bounds(&bounds)
    }

    /// The `pub type` form of the generic declaration: every parameter
    /// carries a default so the bare name (`Request`, `ReadableStream`)
    /// stays usable at every site that does not care about the
    /// parameter. The default is the TS default when one is declared,
    /// otherwise `JsValue`.
    fn type_generics_decl_with_defaults(&self) -> TokenStream {
        if self.type_params.is_empty() {
            return quote! {};
        }
        let params: Vec<TokenStream> = self
            .type_params
            .iter()
            .map(|tp| {
                let decl = CodegenContext::type_param_decl(self.cgctx, &tp.name);
                let default = match self.bounded().filter(|b| b.param == tp.name) {
                    Some(b) => match self.ir_enum(&b.default) {
                        Some(t) => super::typemap::to_syn_type(
                            &t,
                            TypePosition::RETURN,
                            self.cgctx,
                            self.scope,
                            &self.from_module(),
                        ),
                        None => self.type_param_default_tokens(tp),
                    },
                    None => self.type_param_default_tokens(tp),
                };
                quote! { #decl = #default }
            })
            .collect();
        quote! { <#(#params),*> }
    }

    /// Lowering of a type parameter's default in generic-argument
    /// position; see [`super::typemap::type_param_default_tokens`].
    fn type_param_default_tokens(&self, tp: &ts_gen_model::ir::TypeParam) -> TokenStream {
        super::typemap::type_param_default_tokens(
            tp.default.as_ref(),
            self.cgctx,
            self.scope,
            &self.from_module(),
        )
    }

    /// The TS default of a type parameter as a `TypeRef`, `any` when
    /// none is declared. Earlier parameters the default names are
    /// replaced by the arguments `chosen` for them.
    fn type_param_default_ref(
        &self,
        tp: &ts_gen_model::ir::TypeParam,
        chosen: &HashMap<&str, TypeRef>,
    ) -> TypeRef {
        tp.default
            .as_ref()
            .map_or(TypeRef::Any, |d| d.substitute(chosen))
    }

    /// Type-level parameters mentioned by `tys`, in declaration order.
    fn mentioned_type_params(&self, scope: ScopeId, tys: &[&TypeRef]) -> Vec<String> {
        let names = self.mentioned_type_param_names(scope, tys);
        self.type_params
            .iter()
            .filter(|tp| names.contains(&tp.name))
            .map(|tp| tp.name.clone())
            .collect()
    }

    /// Every name in `tys` that resolves to a type parameter in `scope`
    /// (type-level or callable-level), in appearance order.
    fn mentioned_type_param_names(&self, scope: ScopeId, tys: &[&TypeRef]) -> Vec<String> {
        let Some(cgctx) = self.cgctx else {
            return Vec::new();
        };
        let mut names: Vec<String> = Vec::new();
        for ty in tys {
            super::signatures::collect_type_params(ty, cgctx, scope, &mut names);
        }
        names
    }

    /// Generic declaration for Rust helper impls and builder structs. The
    /// erased path keeps the extern declaration's `JsGeneric` bound. The
    /// per-monomorphization path instead needs `IntoWasmAbi` because helper
    /// bodies call generated setters with values of these types, and
    /// `RefIntoWasmAbi` for one a setter takes a `&[T]` of.
    fn helper_generics_decl(&self) -> TokenStream {
        render_generic_bounds(&self.helper_bounds())
    }

    /// [`Self::helper_generics_decl`]'s bound for each type parameter.
    fn helper_bounds(&self) -> Vec<TokenStream> {
        if !CodegenContext::generic_mono(self.cgctx) {
            return self.type_param_bounds();
        }
        let sliced = |name: &str| {
            self.members.iter().any(|m| match m {
                Member::Setter(s) => matches!(
                    &s.type_ref.without_undefined(),
                    TypeRef::Array(e) if e.as_ident() == Some(name)
                ),
                _ => false,
            })
        };
        self.type_params
            .iter()
            .map(|tp| {
                let ident = super::typemap::make_ident(&tp.name);
                let mut bound = quote! { ::wasm_bindgen::convert::IntoWasmAbi };
                if sliced(&tp.name) {
                    bound.extend(quote! { + ::wasm_bindgen::convert::RefIntoWasmAbi });
                }
                if let Some(b) = self.bounded().filter(|b| b.param == tp.name) {
                    let b = super::typemap::make_ident(&b.trait_name);
                    bound.extend(quote! { + #b });
                }
                quote! { #ident: #bound }
            })
            .collect()
    }

    /// The instantiation a factory naming only `mentioned` makes: those
    /// parameters by name and the rest at their declared defaults. Its
    /// helper `impl` generics, and its argument list.
    fn open_instantiation(&self, mentioned: &[String]) -> (TokenStream, TokenStream) {
        let module = self.from_module();
        let mut chosen: HashMap<&str, TypeRef> = HashMap::new();
        let mut bounds = Vec::new();
        let mut args = Vec::new();
        for (tp, bound) in self.type_params.iter().zip(self.helper_bounds()) {
            if mentioned.contains(&tp.name) {
                chosen.insert(&tp.name, TypeRef::ident(tp.name.clone()));
                bounds.push(bound);
                let ident = super::typemap::make_ident(&tp.name);
                args.push(quote! { #ident });
                continue;
            }
            let default = self.type_param_default_ref(tp, &chosen);
            args.push(
                match self
                    .bounded()
                    .filter(|b| b.param == tp.name)
                    .and_then(|b| self.ir_enum(&b.default))
                {
                    Some(t) => super::typemap::to_syn_type(
                        &t,
                        TypePosition::RETURN,
                        self.cgctx,
                        self.scope,
                        &module,
                    ),
                    None => super::typemap::type_param_default_tokens(
                        tp.default.is_some().then_some(&default),
                        self.cgctx,
                        self.scope,
                        &module,
                    ),
                },
            );
            chosen.insert(&tp.name, default);
        }
        (render_generic_bounds(&bounds), quote! { <#(#args),*> })
    }

    /// Tokens for the type's generic-argument list (`<T, …>`) used in
    /// `this: &Type<T, …>` references inside the extern block. Empty
    /// when there are no parameters.
    fn type_generics_args(&self) -> TokenStream {
        if self.type_params.is_empty() {
            return quote! {};
        }
        let idents = self
            .type_params
            .iter()
            .map(|tp| super::typemap::make_ident(&tp.name))
            .collect::<Vec<_>>();
        quote! { <#(#idents),*> }
    }

    /// One `T: ::wasm_bindgen::JsGeneric` token stream per type-level
    /// parameter. Used by per-callable emitters to merge type-level
    /// bounds with method-local bounds (`<T, ...>` collected from
    /// signature types) and ABV widening bounds (`<Tn: TypedArray>`)
    /// into a single `<...>` declaration on each emitted `fn`.
    fn type_param_bounds(&self) -> Vec<TokenStream> {
        let bounded = self.bounded();
        self.type_params
            .iter()
            .map(|tp| match bounded.filter(|b| b.param == tp.name) {
                Some(b) => {
                    let (ident, bound) = (
                        super::typemap::make_ident(&tp.name),
                        super::typemap::make_ident(&b.trait_name),
                    );
                    quote! { #ident: #bound }
                }
                None => CodegenContext::type_param_decl(self.cgctx, &tp.name),
            })
            .collect()
    }

    /// Bounds for type params that appear in any of the supplied
    /// `TypeRef`s but are **not** type-level — i.e. method/getter/setter
    /// -local generics introduced by signature types. Each appears as
    /// `T: ::wasm_bindgen::JsGeneric`, matching the type-level form so
    /// the two lists can be concatenated by [`render_generic_bounds`].
    ///
    /// Names already covered by `self.type_params` are skipped — the
    /// caller composes the two lists in order (type-level first).
    fn local_generic_bounds(&self, scope: ScopeId, tys: &[&TypeRef]) -> Vec<TokenStream> {
        let cgctx = match self.cgctx {
            Some(c) => c,
            None => return Vec::new(),
        };
        let mut names: Vec<String> = Vec::new();
        for ty in tys {
            super::signatures::collect_type_params(ty, cgctx, scope, &mut names);
        }
        let type_level: std::collections::HashSet<&str> =
            self.type_params.iter().map(|tp| tp.name.as_str()).collect();
        names
            .into_iter()
            .filter(|n| !type_level.contains(n.as_str()))
            .map(|n| CodegenContext::type_param_decl(Some(cgctx), &n))
            .collect()
    }

    /// Rust name to use everywhere the class identifier appears in generated
    /// code (`pub type X`, `this: &X`, `static_method_of = X`, …).
    ///
    /// When the declared name collides with a `js_sys` reserved identifier,
    /// `CodegenContext::resolve_collisions` chose a suffixed alternative
    /// (`Global` → `Global_`); this method threads that through. Falls back
    /// to the original `rust_name` when no rename was registered.
    fn effective_rust_name(&self) -> String {
        self.cgctx
            .and_then(|ctx| ctx.renamed_locals.get(&self.rust_name).cloned())
            .unwrap_or_else(|| self.rust_name.clone())
    }

    /// wasm-bindgen resolves the JS class of a constructor or static member
    /// from the return type / `static_method_of` ident and the item's own
    /// `js_namespace`, ignoring the type's `js_name` and `js_namespace`. A
    /// sanitised, renamed, or namespaced type has to spell both out.
    fn js_class_parts(&self) -> Vec<TokenStream> {
        let mut parts = Vec::new();
        let ident = super::typemap::make_ident(&self.effective_rust_name());
        if super::typemap::needs_js_name(&ident, &self.js_name) {
            let js_class = &self.js_name;
            parts.push(quote! { js_class = #js_class });
        }
        parts.extend(super::js_namespace_attr(&self.js_namespace));
        parts
    }

    /// The `ModuleContext` this extern block lives in. Used as the
    /// `from_module` argument to type-emit helpers so cross-module
    /// references get the correct path qualifier.
    #[allow(clippy::wrong_self_convention)]
    fn from_module(&self) -> ModuleContext {
        match &self.module {
            Some(m) => ModuleContext::Module(m.clone()),
            None => ModuleContext::Global,
        }
    }
}

/// Generate a complete `extern "C"` block for a class-like declaration.
pub fn generate_class(
    decl: &ClassDecl,
    ctx: &ModuleContext,
    cgctx: Option<&CodegenContext<'_>>,
    scope: ScopeId,
) -> TokenStream {
    let config = ClassConfig::from_class(decl, ctx, cgctx, scope);
    generate_extern_block(&config)
}

/// Generate a complete `extern "C"` block for a class-like interface.
pub fn generate_class_like_interface(
    decl: &InterfaceDecl,
    ctx: &ModuleContext,
    cgctx: Option<&CodegenContext<'_>>,
    js_namespace: &[String],
    scope: ScopeId,
) -> TokenStream {
    let mut config = ClassConfig::from_interface(decl, ctx, cgctx, scope, false);
    config.js_namespace = js_namespace.to_vec();
    let extern_block = generate_extern_block(&config);
    let traits = config.family_traits();
    quote! {
        #extern_block
        #traits
    }
}

/// Generate a complete `extern "C"` block for a class inside a namespace, with `js_namespace`.
pub fn generate_class_with_js_namespace(
    decl: &ClassDecl,
    ctx: &ModuleContext,
    js_namespace: &[String],
    cgctx: Option<&CodegenContext<'_>>,
    scope: ScopeId,
) -> TokenStream {
    let mut config = ClassConfig::from_class(decl, ctx, cgctx, scope);
    config.js_namespace = js_namespace.to_vec();
    generate_extern_block(&config)
}

/// Generate a simple extern "C" block for a dictionary interface.
/// Temporary until M5 implements proper dictionary builders.
pub fn generate_dictionary_extern(
    decl: &InterfaceDecl,
    ctx: &ModuleContext,
    cgctx: Option<&CodegenContext<'_>>,
    js_namespace: &[String],
    scope: ScopeId,
) -> TokenStream {
    let mut config = ClassConfig::from_interface(decl, ctx, cgctx, scope, true);
    config.js_namespace = js_namespace.to_vec();

    let extern_block = generate_extern_block(&config);
    let factory = generate_dictionary_factory(&config.with_first_parent_members(decl));
    let traits = config.family_traits();

    quote! {
        #extern_block
        #factory
        #traits
    }
}

/// A dictionary's field, as the IR states it.
struct Field<'a> {
    js_name: &'a str,
    /// The getter's doc.
    doc: Option<String>,
    /// Whether the type binds a setter of it.
    writable: bool,
    /// The scope its type resolves in.
    scope: ScopeId,
    /// The bindings of its setters, as the extern block emits them, or of
    /// the writes its constructors make where it has no setter.
    setters: Vec<FunctionSignature>,
}

/// The fields of the dictionary `config` describes, in member order: each
/// getter the IR declares, with the bindings of the setters it declares
/// beside it.
fn dictionary_fields<'a>(config: &'a ClassConfig) -> Vec<Field<'a>> {
    use super::ir_callables::{Form, Site};
    let Some((cgctx, ir)) = config.cgctx.and_then(|c| Some((c, c.ir.as_ref()?))) else {
        return Vec::new();
    };
    let Some(site) = ir_site(config, Form::Get) else {
        return Vec::new();
    };
    // A family's children inherit the fields its parents declare.
    let mut parents = Vec::new();
    if cgctx.experimental_generic_mono {
        let families = &ir.families;
        let mut at = config
            .ir_location()
            .and_then(|loc| families.instances.get(loc).or(families.inherited.get(loc)));
        while let Some((parent, _)) = at {
            parents.push(parent);
            at = families.instances.get(parent);
        }
    }
    let sites = std::iter::once(site).chain(parents.iter().map(|parent| Site {
        module: parent.module.as_deref(),
        path: &parent.path,
        form: Form::Get,
    }));
    let sites: Vec<Site<'_>> = sites.collect();
    let field = |g: &'a GetterMember| {
        let stated = |&site| Some((site, ir.field(cgctx.gctx, &site, &g.js_name, g.scope)?));
        let (_, doc) = sites.iter().find_map(stated)?;
        // A setter the type binds: one a parent Rust doesn't emit declares
        // (`Error`'s `stack`) is none of its own.
        let sets = |m: &Member| matches!(m, Member::Setter(s) if s.js_name == g.js_name);
        let writable = config.members.iter().any(sets);
        let form = match writable {
            true => Form::Set,
            false => Form::Fill,
        };
        let mut names = LocalScope::default();
        Some(Field {
            js_name: &g.js_name,
            doc,
            writable,
            scope: g.scope,
            setters: setter_signatures(config, form, &g.js_name, g.scope, false, &mut names),
        })
    };
    config
        .members
        .iter()
        .filter_map(|m| match m {
            Member::Getter(g) => field(g),
            _ => None,
        })
        .collect()
}

/// The constructors of the plain object `config` describes: the IR's, or
/// one filling nothing where it states none.
fn object_constructors(config: &ClassConfig) -> Vec<super::from_ir::ObjectNew> {
    let stated = || {
        let cgctx = config.cgctx?;
        let site = ir_site(config, super::ir_callables::Form::Constructor)?;
        let ir = cgctx.ir.as_ref()?;
        let field = |name: &str| {
            let reads = |m: &Member| matches!(m, Member::Getter(g) if g.js_name == name);
            config.members.iter().any(reads)
        };
        Some(ir.object_constructors(cgctx.gctx, &site, config.scope, &field))
    };
    match stated() {
        Some(constructors) if !constructors.is_empty() => constructors,
        _ => vec![Default::default()],
    }
}

/// The literals `constructor` fills, as a factory's suffix (`_auto`).
fn filled_literals(constructor: &super::from_ir::ObjectNew) -> String {
    use super::from_ir::Fill;
    use ts_gen_model::util::naming::number_literal_snake;
    let word = |fill: &Fill| match fill {
        Fill::Literal(TypeRef::StringLiteral(s)) => Some(to_snake_case(s)),
        Fill::Literal(TypeRef::NumberLiteral(n)) => Some(number_literal_snake(*n)),
        Fill::Literal(TypeRef::BooleanLiteral(b)) => Some(b.to_string()),
        Fill::Literal(TypeRef::Null) => Some("null".to_string()),
        _ => None,
    };
    let words = constructor.fields.iter().filter_map(|(_, fill)| word(fill));
    words.map(|w| format!("_{w}")).collect()
}

/// Generate a Rust `impl` block with `new()` and `builder()` for a
/// dictionary interface, from what the IR states: a factory per object
/// constructor, taking its arguments as the constructor does, and a
/// builder method per binding of an optional field's setters.
///
/// Produces:
/// ```ignore
/// impl ResponseInit {
///     pub fn new() -> Self { ... }
///     pub fn builder() -> ResponseInitBuilder { ... }
/// }
///
/// pub struct ResponseInitBuilder { inner: ResponseInit }
/// impl ResponseInitBuilder {
///     pub fn status(self, val: f64) -> Self { ... }
///     pub fn headers(self, val: &Headers) -> Self { ... }
///     pub fn build(self) -> ResponseInit { ... }
/// }
/// ```
pub(crate) fn generate_dictionary_factory(config: &ClassConfig) -> TokenStream {
    let rust_type_ident = super::typemap::make_ident(&config.effective_rust_name());
    let builder_name_ident = super::typemap::make_ident(&format!("{}Builder", config.rust_name));
    // The type's generic-arg list (`<T, …>`) — applied to every
    // mention of `rust_type` / `builder_name` as a *type*. Empty
    // for non-generic dictionaries, in which case `quote!`
    // interpolation leaves the bare identifier intact.
    let type_args = config.type_generics_args();
    let type_decl = config.helper_generics_decl();
    let builder_struct_decl = config.struct_generics_decl();
    let rust_type = quote! { #rust_type_ident #type_args };
    let builder_name = quote! { #builder_name_ident #type_args };

    let fields = dictionary_fields(config);
    let constructors = object_constructors(config);
    // A factory whose arguments leave a type parameter open makes the
    // default instantiation, and its `_typed` twin any other.
    let generic = !config.type_params.is_empty();
    let typed = |name: String, open: bool| {
        super::typemap::make_ident(&match open {
            true => format!("{name}_typed"),
            false => name,
        })
    };
    let bare_new = typed("new".into(), generic);
    let default_impl = quote! {
        impl #type_decl Default for #rust_type {
            fn default() -> Self {
                Self::#bare_new()
            }
        }
    };

    // A builder sets the fields a constructor leaves unset. Without any,
    // the builder type is dead weight: it would carry only
    // `pub fn build(self) -> Foo` with nothing to chain. See the
    // dictionary-builder convention in `CONVENTIONS.md` for the rule.
    let filled = |f: &Field| {
        let fills = |c: &super::from_ir::ObjectNew| c.fields.iter().any(|(n, _)| n == f.js_name);
        constructors.iter().all(fills)
    };
    let optional: Vec<&Field> = fields.iter().filter(|f| f.writable && !filled(f)).collect();
    let emit_builder = !optional.is_empty();

    // Per field a constructor fills, its *options*: the literal the fill
    // writes, or one per binding of its argument. Each becomes one cell in
    // the cartesian product across fields.
    enum FieldOption {
        /// A literal baked into the body. No param contributed.
        Literal {
            /// JS field name (`disposition`) — used for the doc bullet.
            field_js_name: String,
            field_doc: Option<String>,
            /// TS source form of the literal — `"inline"`, `42`, `true` —
            /// rendered into the bullet as
            /// `` `disposition: "inline"` ``.
            literal_display: String,
            /// The setter call's receiver-less form: `set_x("a")`.
            call: TokenStream,
        },
        /// Free-form value: contributes a normal positional parameter. A
        /// `null` arm's is the `null` itself, which its setter passes.
        Value {
            field_doc: Option<String>,
            param: ConcreteParam,
            /// The scope the field's type resolves in.
            scope: ScopeId,
            setter_ident: syn::Ident,
        },
    }

    // The setters only the factories call: of a `readonly` field, and of a
    // literal no setter takes as its primitive (a branch's discriminator,
    // which the public setter takes by its enum).
    let private: std::cell::RefCell<Vec<(String, TokenStream)>> = Default::default();
    let this_generics = config.type_generics_args();
    let fn_generics = render_generic_bounds(&config.type_param_bounds());
    for f in fields.iter().filter(|f| !f.writable) {
        for item in setter_items(config, f.js_name, &f.setters, false) {
            private.borrow_mut().push((String::new(), item));
        }
    }
    let literal_option = |f: &Field, literal: &TypeRef| {
        let (literal_display, value, primitive, ty, word) = match literal {
            TypeRef::NumberLiteral(n) => (
                n.to_string(),
                super::inline_wrappers::number(*n),
                TypeRef::Number,
                quote! { f64 },
                "f64",
            ),
            TypeRef::BooleanLiteral(b) => (
                b.to_string(),
                quote! { #b },
                TypeRef::Boolean,
                quote! { bool },
                "bool",
            ),
            TypeRef::StringLiteral(s) => (
                format!("\"{s}\""),
                quote! { #s },
                TypeRef::String,
                quote! { &str },
                "str",
            ),
            TypeRef::Null => (
                "null".to_string(),
                quote! { &::wasm_bindgen::JsValue::NULL },
                TypeRef::Null,
                quote! { &::wasm_bindgen::JsValue },
                "null",
            ),
            _ => return None,
        };
        let takes = |sig: &&FunctionSignature| matches!(&sig.params[..], [p] if p.type_ref.without_undefined() == primitive);
        let call = match f.setters.iter().find(takes) {
            Some(sig) => {
                let setter = super::typemap::make_ident(&sig.rust_name);
                // A `null` arm's setter passes `null` itself.
                let value = (primitive != TypeRef::Null).then_some(value);
                quote! { #setter(#value) }
            }
            None => {
                let name = config.setter_name(MemberKind::Property, f.js_name);
                let name = format!("__{name}_{word}");
                let setter = super::typemap::make_ident(&name);
                let mut private = private.borrow_mut();
                if !private.iter().any(|(n, _)| *n == name) {
                    let js_name = f.js_name;
                    let item = quote! {
                        #[wasm_bindgen(method, setter, js_name = #js_name)]
                        fn #setter #fn_generics (this: &#rust_type_ident #this_generics, val: #ty);
                    };
                    private.push((name, item));
                }
                quote! { #setter(#value) }
            }
        };
        Some(FieldOption::Literal {
            field_js_name: f.js_name.to_string(),
            field_doc: f.doc.clone(),
            literal_display,
            call,
        })
    };
    // The bindings of the argument the constructor `index` writes to `f`,
    // each through the setter of the field that takes its type, or one of
    // its own where none does (`"x" | "y"` of a `mode` read as more).
    let argument_options = |f: &Field, index: usize| {
        use super::ir_callables::{build_setter, Callable, Form, Setter};
        let name = config.setter_name(MemberKind::Property, f.js_name);
        let written = build_setter(
            &Callable {
                js_name: &super::from_ir::fill_key(index, f.js_name),
                rust_name: Some(&format!("__{name}")),
                kind: SignatureKind::Setter,
                module: &config.from_module(),
                scopes: &[f.scope],
                constructs: None,
            },
            ir_site(config, Form::Fill),
            Setter {
                writes: None,
                warn: false,
            },
            &mut LocalScope::default(),
            config.cgctx,
        );
        let mut options = Vec::new();
        for mut sig in written {
            let Some(param) = sig.params.first().cloned() else {
                continue;
            };
            let takes = |s: &&FunctionSignature| matches!(&s.params[..], [p] if p.type_ref == param.type_ref && p.slice_mode == param.slice_mode);
            match f.setters.iter().find(takes) {
                Some(setter) => sig.rust_name = setter.rust_name.clone(),
                None if param.type_ref == TypeRef::Null => continue,
                None => {
                    let mut private = private.borrow_mut();
                    if private.iter().any(|(n, _)| *n == sig.rust_name) {
                        sig.rust_name = format!("{}_{index}", sig.rust_name);
                    }
                    let items = setter_items(config, f.js_name, std::slice::from_ref(&sig), false);
                    private.extend(items.into_iter().map(|item| (sig.rust_name.clone(), item)));
                }
            }
            options.push(FieldOption::Value {
                field_doc: f.doc.clone(),
                param: ConcreteParam {
                    name: config.member_base(MemberKind::Property, f.js_name),
                    ..param
                },
                scope: sig.body_scope,
                setter_ident: super::typemap::make_ident(&sig.rust_name),
            });
        }
        options
    };

    // For each combo: collect the value params (literals contribute no
    // param) plus the markdown bullets that document this variant. Literal
    // bullets render the baked-in value; value bullets read off the
    // field's doc.
    struct ComboPlan {
        value_params: Vec<ConcreteParam>,
        value_scopes: Vec<ScopeId>,
        init_calls: Vec<TokenStream>,
        arg_idents: Vec<syn::Ident>,
        /// Lines like `` `disposition: "inline"`: <getter doc> `` that
        /// describe the literals baked into this variant.
        literal_doc_bullets: Vec<String>,
        /// Lines like `` `from`: <getter doc> `` describing the
        /// caller-provided fields.
        provided_doc_bullets: Vec<String>,
        /// `` `disposition: "inline"` `` for each literal baked in, for the
        /// summary line.
        inlined: Vec<String>,
        /// Whether any baked-in literal's field has JSDoc to list.
        inlined_documented: bool,
    }

    let mut builder_variants: Vec<TokenStream> = Vec::new();
    let mut new_variants: Vec<TokenStream> = Vec::new();
    // The plain factories of each open instantiation, by the type
    // parameters its arguments mention.
    let mut open_variants: Vec<(Vec<String>, Vec<TokenStream>)> = Vec::new();
    let mut emitted_names: HashSet<String> = HashSet::new();
    // What the factory of each bare or literal name takes.
    let mut taken: Vec<(String, Vec<ConcreteParam>)> = Vec::new();
    // Whether a factory takes no argument, which `Default` calls.
    let mut bare = false;

    // The plans of the constructors, those of a branch that fill the same
    // literals together: they differ by what they take, as the overloads
    // of one callable do.
    type Literals<'a> = Vec<(&'a String, &'a TypeRef)>;
    let mut groups: Vec<(String, Literals<'_>, String, Vec<ComboPlan>)> = Vec::new();
    for constructor in &constructors {
        // A branch's constructor is named for its literal (`new_inline`).
        let branch = match constructor.name.as_deref() {
            Some(name) => match name.parse::<f64>() {
                Ok(n) => format!("_{}", ts_gen_model::util::naming::number_literal_snake(n)),
                Err(_) => format!("_{}", to_snake_case(name)),
            },
            None => String::new(),
        };
        // The cartesian product axes of the fields it fills, or the name
        // of one no binding sets.
        let mut field_dims: Vec<Vec<FieldOption>> = Vec::new();
        for (name, fill) in &constructor.fields {
            use super::from_ir::Fill;
            let field = fields.iter().find(|f| f.js_name == name);
            let options: Vec<FieldOption> = match (field, fill) {
                (Some(f), Fill::Literal(literal)) => {
                    literal_option(f, literal).into_iter().collect()
                }
                (Some(f), Fill::Argument) => argument_options(f, constructor.index),
                (None, _) => Vec::new(),
            };
            if options.is_empty() {
                if let Some(c) = config.cgctx {
                    let at = match ir_site(config, super::ir_callables::Form::Set) {
                        Some(site) => {
                            let module = site.module.map(|m| format!("{m}:")).unwrap_or_default();
                            format!("{module}{}", site.path.join("."))
                        }
                        None => config.js_name.clone(),
                    };
                    c.warn(format!(
                        "`{at}.{name}`: a required field without a setter; `new` and \
                         `builder` skipped",
                    ));
                }
                // No factory can build it, so it has no builder either.
                return quote! {};
            }
            field_dims.push(options);
        }

        // Cap the dict-factory cartesian. The product across
        // required fields can blow up (a 13-required-field dict
        // with a few small unions each is the case that motivated
        // this cap — workers-types' `AIGatewayHeaders`).
        // Above the cap, every field's options collapse to its
        // single idiomatic-LUB Value option so the cartesian
        // degenerates to one combo.
        const DICT_FACTORY_COMBO_LIMIT: usize = 64;
        let combo_count: usize = field_dims
            .iter()
            .fold(1usize, |a, d| a.saturating_mul(d.len()));
        if combo_count > DICT_FACTORY_COMBO_LIMIT {
            if let Some(c) = config.cgctx {
                c.warn(format!(
                    "dictionary `{}` factory cartesian is {} combinations (above the \
                     {}-combo limit) — collapsing each required field's setter \
                     overloads to its idiomatic form and suppressing ABI fan-out \
                     for this required set",
                    config.rust_name, combo_count, DICT_FACTORY_COMBO_LIMIT,
                ));
            }
            for dim in &mut field_dims {
                // Keep only the first option (the idiomatic /
                // first-listed setter for the field). All other
                // alternatives are dropped — the wrapper builder's
                // fluent setters still expose them on a per-field
                // basis, no combinatorial cost there.
                dim.truncate(1);
            }
        }

        // Cartesian product across field dimensions → list of combos
        // (each is a Vec<&FieldOption>).
        let mut combos: Vec<Vec<&FieldOption>> = vec![vec![]];
        for dim in &field_dims {
            combos = combos
                .into_iter()
                .flat_map(|prefix| {
                    dim.iter().map(move |opt| {
                        let mut next = prefix.clone();
                        next.push(opt);
                        next
                    })
                })
                .collect();
        }

        let mut plans: Vec<ComboPlan> = Vec::with_capacity(combos.len());
        for combo in &combos {
            let mut value_params: Vec<ConcreteParam> = Vec::new();
            let mut value_scopes: Vec<ScopeId> = Vec::new();
            let mut init_calls: Vec<TokenStream> = Vec::new();
            let mut arg_idents: Vec<syn::Ident> = Vec::new();
            let mut literal_doc_bullets: Vec<String> = Vec::new();
            let mut provided_doc_bullets: Vec<String> = Vec::new();
            let mut inlined: Vec<String> = Vec::new();
            let mut inlined_documented = false;
            for opt in combo {
                match opt {
                    FieldOption::Literal {
                        field_js_name,
                        field_doc,
                        literal_display,
                        call,
                    } => {
                        init_calls.push(quote! { inner.#call; });
                        let bullet_head = format!("`{field_js_name}: {literal_display}`");
                        inlined.push(bullet_head.clone());
                        inlined_documented |= field_doc.is_some();
                        literal_doc_bullets.push(match field_doc {
                            Some(doc) => format!("* {bullet_head} - {}", doc.trim()),
                            None => format!("* {bullet_head}"),
                        });
                    }
                    // A `null` arm's setter passes `null` itself, so the arm
                    // only names the factory (`new_with_null`).
                    FieldOption::Value {
                        param,
                        scope,
                        setter_ident,
                        ..
                    } if matches!(param.type_ref, ts_gen_model::ir::TypeRef::Null) => {
                        init_calls.push(quote! { inner.#setter_ident(); });
                        value_params.push(param.clone());
                        value_scopes.push(*scope);
                    }
                    FieldOption::Value {
                        field_doc,
                        param,
                        scope,
                        setter_ident,
                    } => {
                        let arg_ident =
                            super::signatures::dictionary_param_ident(&param.name, config.cgctx);
                        arg_idents.push(arg_ident.clone());
                        init_calls.push(quote! { inner.#setter_ident(#arg_ident); });
                        value_params.push(param.clone());
                        value_scopes.push(*scope);
                        if let Some(doc) = field_doc {
                            let bullet_head = format!("`{}`", param.name);
                            provided_doc_bullets.push(format!("* {bullet_head} - {}", doc.trim()));
                        }
                    }
                }
            }
            plans.push(ComboPlan {
                value_params,
                value_scopes,
                init_calls,
                arg_idents,
                literal_doc_bullets,
                provided_doc_bullets,
                inlined,
                inlined_documented,
            });
        }

        let mut literals: Literals<'_> = Vec::new();
        for (name, fill) in &constructor.fields {
            if let super::from_ir::Fill::Literal(literal) = fill {
                literals.push((name, literal));
            }
        }
        match (groups.iter_mut()).find(|(b, l, ..)| *b == branch && *l == literals) {
            Some((.., together)) => together.extend(plans),
            None => groups.push((branch, literals, filled_literals(constructor), plans)),
        }
    }
    for (branch, _, literals, plans) in &groups {
        // The `_with_X[_and_Y]` suffixes of the group's combos.
        let named = |p: &ComboPlan| {
            let mut params = p.value_params.clone();
            for (param, &scope) in params.iter_mut().zip(&p.value_scopes) {
                if let Some(c) = config.cgctx {
                    param.type_ref = super::ir_callables::nameable(c, scope, &param.type_ref);
                }
            }
            params
        };
        let group_params: Vec<Vec<ConcreteParam>> = plans.iter().map(named).collect();
        let value_suffixes = crate::signatures::compute_suffixes(&group_params);

        for ((plan, value_suffix), given) in plans.iter().zip(&value_suffixes).zip(group_params) {
            let mut full_suffix = format!("{branch}{value_suffix}");
            // A constructor whose arguments an earlier one's take is named
            // for the literals it fills (`new_auto`), and one whose name is
            // still another's for what it takes beside that one
            // (`new_with_x_or_y`).
            if emitted_names.contains(&full_suffix) {
                full_suffix = format!("{literals}{value_suffix}");
            }
            if let Some((_, first)) = taken.iter().find(|(name, _)| *name == full_suffix) {
                let apart = crate::signatures::compute_suffixes(&[first.clone(), given.clone()]);
                full_suffix.push_str(&apart[1]);
            }
            if !emitted_names.insert(full_suffix.clone()) {
                continue;
            }
            taken.push((full_suffix.clone(), given));
            bare |= full_suffix.is_empty() && plan.arg_idents.is_empty();
            let (value_params, value_scopes): (Vec<ConcreteParam>, Vec<ScopeId>) = plan
                .value_params
                .iter()
                .zip(&plan.value_scopes)
                .filter(|(p, _)| !matches!(p.type_ref, TypeRef::Null))
                .map(|(p, s)| (p.clone(), *s))
                .unzip();
            let DictionaryParams {
                bounds: abv_bounds,
                helper_where_clause,
                params: params_tokens,
                ..
            } = super::signatures::generate_dictionary_params_in(
                &value_params,
                &value_scopes,
                config.cgctx,
                config.scope,
                &config.from_module(),
            );
            // Factory functions live inside `impl<T: ...> Foo<T>`,
            // which already declares the type-level bounds — Rust
            // forbids redeclaring them on the `fn`. Only the
            // method-local bounds (collected from this combo's
            // value params) and ABV widening bounds belong on the
            // `fn`'s `<...>`. The extern block, by contrast,
            // redeclares all bounds because each `pub fn` there is
            // independent (see `generic_params_for_method`).
            let mut combo_bounds: Vec<TokenStream> = Vec::new();
            let combo_param_tys: Vec<&TypeRef> = value_params.iter().map(|p| &p.type_ref).collect();
            combo_bounds.extend(config.local_generic_bounds(config.scope, &combo_param_tys));
            combo_bounds.extend(abv_bounds);
            let generics = render_generic_bounds(&combo_bounds);
            // A parameter can lower to a type naming one its `TypeRef`
            // doesn't (a family's `Units::PluralizeUnits`).
            let named = config.mentioned_type_params(config.scope, &combo_param_tys);
            let mentioned: Vec<String> = config
                .type_params
                .iter()
                .map(|tp| tp.name.clone())
                .filter(|n| {
                    named.contains(n)
                        || super::signatures::mentions_param(
                            quote! { #params_tokens #helper_where_clause },
                            &HashSet::from([n.clone()]),
                        )
                })
                .collect();
            let open = mentioned.len() < config.type_params.len();
            let new_ident = typed(format!("new{full_suffix}"), open);
            let builder_ident = typed(format!("builder{full_suffix}"), open);
            let mut plain: Vec<TokenStream> = Vec::new();
            let init_calls = &plan.init_calls;
            let arg_idents = &plan.arg_idents;

            // Compose the doc block: a summary naming the literals baked
            // into the function name, then `## Inlined fields` when one of
            // them has JSDoc to show, then the documented caller-supplied
            // fields.
            let doc_attr = |summary_verb: &str| {
                let mut sections: Vec<String> = Vec::new();
                if !plan.inlined.is_empty() {
                    sections.push(format!(
                        "{summary_verb} with {}.",
                        join_with_and(&plan.inlined)
                    ));
                }
                if plan.inlined_documented {
                    sections.push(format!(
                        "## Inlined fields\n\n{}",
                        plan.literal_doc_bullets.join("\n")
                    ));
                }
                // Alone, the argument bullets need no heading.
                if !plan.provided_doc_bullets.is_empty() {
                    let bullets = plan.provided_doc_bullets.join("\n");
                    sections.push(if sections.is_empty() {
                        bullets
                    } else {
                        format!("## Arguments\n\n{bullets}")
                    });
                }
                if sections.is_empty() {
                    quote! {}
                } else {
                    super::doc_tokens(&Some(sections.join("\n\n")))
                }
            };
            let new_doc = doc_attr("Construct");
            let builder_doc = doc_attr("Start a builder");

            if emit_builder {
                // `builder*` returns the wrapper struct so callers can
                // chain setters; `new*` is just
                // `<Type>::<builder>(reqs).build()`.
                //
                // No-required case has zero `init_calls`, so we inline
                // the factory directly into the struct literal where
                // the field type pins inference. The required-args
                // case keeps a `let inner: <Type>` so setter calls
                // type-resolve before construction.
                //
                // Returns are spelled out as `Foo<T>` /
                // `FooBuilder<T>` rather than `Self`, so the
                // generic and non-generic cases produce identical
                // structure and no `Self` substitution is needed
                // when the body is composed inside an
                // `impl<T> Foo<T>` block.
                let builder_body = if init_calls.is_empty() {
                    quote! {
                        #builder_name_ident {
                            inner: JsCast::unchecked_into(js_sys::Object::new()),
                        }
                    }
                } else {
                    quote! {
                        let inner: #rust_type = JsCast::unchecked_into(js_sys::Object::new());
                        #(#init_calls)*
                        #builder_name_ident { inner }
                    }
                };
                if open {
                    let (_, args) = config.open_instantiation(&mentioned);
                    let plain_ident = typed(format!("builder{full_suffix}"), false);
                    plain.push(quote! {
                        #builder_doc
                        pub fn #plain_ident #generics (#params_tokens) -> #builder_name_ident #args
                        #helper_where_clause
                        {
                            Self::#builder_ident(#(#arg_idents),*)
                        }
                    });
                }
                builder_variants.push(quote! {
                    #builder_doc
                    pub fn #builder_ident #generics (#params_tokens) -> #builder_name
                    #helper_where_clause
                    {
                        #builder_body
                    }
                });
                new_variants.push(quote! {
                    #new_doc
                    pub fn #new_ident #generics (#params_tokens) -> #rust_type
                    #helper_where_clause
                    {
                        Self::#builder_ident(#(#arg_idents),*).build()
                    }
                });
            } else {
                // No useful builder: the type has no optional fields at
                // all. Inline the construction into `new_*` and skip the
                // redundant `builder_*`.
                let body = if init_calls.is_empty() {
                    quote! {
                        JsCast::unchecked_into(js_sys::Object::new())
                    }
                } else {
                    quote! {
                        let inner: #rust_type = JsCast::unchecked_into(js_sys::Object::new());
                        #(#init_calls)*
                        inner
                    }
                };
                new_variants.push(quote! {
                    #new_doc
                    pub fn #new_ident #generics (#params_tokens) -> #rust_type
                    #helper_where_clause
                    {
                        #body
                    }
                });
            }
            if open {
                let plain_ident = typed(format!("new{full_suffix}"), false);
                plain.insert(
                    0,
                    quote! {
                        #new_doc
                        pub fn #plain_ident #generics (#params_tokens) -> Self
                        #helper_where_clause
                        {
                            Self::#new_ident(#(#arg_idents),*)
                        }
                    },
                );
                match open_variants.iter_mut().find(|(m, _)| *m == mentioned) {
                    Some((_, variants)) => variants.extend(plain),
                    None => open_variants.push((mentioned, plain)),
                }
            }
        }
    }

    // Fluent methods on the wrapper for optional fields. Required fields
    // are intentionally absent — they're only settable through `builder`.
    // (Empty when `!emit_builder`, since there's nothing to chain.)
    let mut builder_methods: Vec<TokenStream> = Vec::new();
    for f in &optional {
        let base = config.member_base(MemberKind::Property, f.js_name);
        let setter_name = config.setter_name(MemberKind::Property, f.js_name);
        for sig in &f.setters {
            // The builder has no methods of its own to avoid, so it follows
            // the getter's name, with the setter's expansion suffix.
            let suffix = sig.rust_name.strip_prefix(&setter_name).unwrap_or_default();
            let builder_method_name = if suffix.is_empty() {
                public_rust_name(&base)
            } else {
                let stem = config.member_stem(MemberKind::Property, f.js_name);
                public_rust_name(&format!("{stem}{suffix}"))
            };
            let method_ident = super::typemap::make_ident(&builder_method_name);
            let setter_ident = super::typemap::make_ident(&sig.rust_name);
            // A `null` arm sets the field to `null` (`.label_with_null()`).
            let sig_params: Vec<ConcreteParam> = sig
                .params
                .iter()
                .filter(|p| !matches!(p.type_ref, TypeRef::Null))
                .cloned()
                .collect();
            // Mirrors `generate_setter`: an `ArrayBufferView` param is a
            // `<T: TypedArray>` generic on the extern setter, so the fluent
            // method that forwards to it must carry the same bound.
            let DictionaryParams {
                bounds: abv_bounds,
                helper_where_clause,
                params,
                ..
            } = generate_dictionary_params(
                &sig_params,
                config.cgctx,
                sig.body_scope,
                &config.from_module(),
            );
            let generics = render_generic_bounds(&abv_bounds);
            let param_idents: Vec<_> = sig_params
                .iter()
                .map(|p| super::signatures::dictionary_param_ident(&p.name, config.cgctx))
                .collect();
            builder_methods.push(quote! {
                pub fn #method_ident #generics (self, #params) -> Self
                #helper_where_clause
                {
                    self.inner.#setter_ident(#(#param_idents),*);
                    self
                }
            });
        }
    }

    let default_impl = bare.then_some(default_impl);
    let private = private.into_inner();
    let private = (!private.is_empty()).then(|| {
        let attr = CodegenContext::extern_attr(config.cgctx, config.module.as_deref());
        let items = private.iter().map(|(_, item)| item);
        quote! {
            #attr
            extern "C" {
                #(#items)*
            }
        }
    });
    let open_impls = open_variants.iter().map(|(mentioned, variants)| {
        let (decl, args) = config.open_instantiation(mentioned);
        quote! {
            impl #decl #rust_type_ident #args {
                #(#variants)*
            }
        }
    });
    if emit_builder {
        quote! {
            impl #type_decl #rust_type {
                #(#new_variants)*
                #(#builder_variants)*
            }
            #(#open_impls)*
            #default_impl
            #private

            pub struct #builder_name_ident #builder_struct_decl {
                inner: #rust_type,
            }

            impl #type_decl #builder_name {
                #(#builder_methods)*

                pub fn build(self) -> #rust_type {
                    self.inner
                }
            }

            impl #type_decl From<#rust_type> for #builder_name {
                fn from(inner: #rust_type) -> Self {
                    Self { inner }
                }
            }
        }
    } else {
        // All-required dictionary: the builder would be empty, so we
        // emit only `new*` factories on the dictionary type itself.
        quote! {
            impl #type_decl #rust_type {
                #(#new_variants)*
            }
            #(#open_impls)*
            #default_impl
            #private
        }
    }
}

/// `a`, `a and b`, `a, b and c`.
fn join_with_and(items: &[String]) -> String {
    match items {
        [] => String::new(),
        [only] => only.clone(),
        [init @ .., last] => format!("{} and {last}", init.join(", ")),
    }
}

/// Free a member base reserved by [`ClassConfig::reserved_names`], in both
/// its spellings, for its member to declare.
fn unreserve_base(names: &mut LocalScope, base: &str) {
    names.unreserve(base);
    names.unreserve(&public_rust_name(base));
}

/// Build the full `#[wasm_bindgen] extern "C" { ... }` block.
///
/// All naming happens through a single `names` set that spans the entire
/// extern block. Members are processed in declaration order. Methods with the
/// same `js_name` (TypeScript overloads) are grouped and expanded together as
/// one unit — overloads feed into the same expansion, producing disambiguated
/// `_with_`/`_and_` suffixes across all overloads rather than opaque `_1` suffixes.
///
/// Each name — including `try_` variants — is declared in that scope, which
/// guarantees uniqueness by appending numeric suffixes on collision.
pub(crate) fn generate_extern_block(config: &ClassConfig) -> TokenStream {
    use std::collections::HashMap;
    use ts_gen_model::ir::{ConstructorMember, MethodMember, StaticMethodMember};

    let mut items = Vec::new();
    let mut names = config.reserved_names();

    // Pre-group methods/statics/constructors by js_name.
    // We iterate config.members in declaration order, so the first occurrence of
    // each js_name determines where its expanded signatures appear in the output.
    let mut method_groups: HashMap<String, Vec<&MethodMember>> = HashMap::new();
    let mut static_method_groups: HashMap<String, Vec<&StaticMethodMember>> = HashMap::new();
    let mut constructor_overloads: Vec<&ConstructorMember> = Vec::new();

    for member in &config.members {
        match member {
            Member::Constructor(ctor) => {
                constructor_overloads.push(ctor);
            }
            Member::Method(m) => {
                method_groups.entry(m.js_name.clone()).or_default().push(m);
            }
            Member::StaticMethod(m) => {
                static_method_groups
                    .entry(m.js_name.clone())
                    .or_default()
                    .push(m);
            }
            _ => {}
        }
    }

    // Rust items emitted beside the extern block (`Display`).
    let mut impls: Vec<TokenStream> = Vec::new();

    // Track which method groups have been expanded (by js_name).
    let mut expanded_methods: HashSet<String> = HashSet::new();
    let mut expanded_static_methods: HashSet<String> = HashSet::new();
    let mut expanded_constructors = false;

    // 1. Type declaration with attributes
    items.push(generate_type_decl(config));

    // 2. Process all members in declaration order through the single naming pass.
    //    When we encounter the first member of a method group, expand all overloads
    //    of that group together. Skip subsequent members of the same group.
    let module = config.from_module();
    for member in &config.members {
        match member {
            Member::Constructor(_) => {
                if expanded_constructors {
                    continue;
                }
                expanded_constructors = true;

                // The constructor names the bare class and
                // `generate_expanded_constructor` instantiates only the
                // parameters its arguments mention; the rest default.
                let return_type = TypeRef::ident(config.rust_name.clone());
                // Each constructor resolves in the body of the declaration
                // it is written in, or in its construct signature's own
                // scope when that declares `<T>` (`new <T>(…): Foo<T>`).
                let scopes: Vec<ScopeId> = constructor_overloads.iter().map(|c| c.scope).collect();
                let sigs = super::ir_callables::build(
                    &super::ir_callables::Callable {
                        js_name: &config.js_name,
                        rust_name: None,
                        kind: SignatureKind::Constructor,
                        module: &module,
                        scopes: &scopes,
                        constructs: Some(&return_type),
                    },
                    ir_site(config, super::ir_callables::Form::Constructor),
                    &mut names,
                    config.cgctx,
                );
                for sig in &sigs {
                    items.push(generate_expanded_constructor(config, sig, &mut names));
                }
            }
            Member::Method(m) => {
                if expanded_methods.contains(&m.js_name) {
                    continue;
                }
                expanded_methods.insert(m.js_name.clone());

                let group = &method_groups[&m.js_name];
                let scopes: Vec<ScopeId> = group.iter().map(|m| m.body_scope).collect();
                let base = config.member_base(MemberKind::Method, &m.js_name);
                unreserve_base(&mut names, &base);
                let spec = super::ir_callables::Callable {
                    js_name: &m.js_name,
                    rust_name: Some(&base),
                    kind: SignatureKind::Method,
                    module: &module,
                    scopes: &scopes,
                    constructs: None,
                };
                let form = super::ir_callables::Form::Method;
                let mut sigs = super::ir_callables::build(
                    &spec,
                    ir_site(config, form),
                    &mut names,
                    config.cgctx,
                );
                let twins = config.typed_twins(&spec, form, &sigs, &mut names);
                if let Some(display) = display_to_string(config, &mut sigs, &mut names) {
                    items.extend(display.binding);
                    impls.push(display.impl_);
                }
                if let Some(iterable) = into_iterator(config, &sigs, &mut names) {
                    items.extend(iterable.binding);
                    impls.push(iterable.impl_);
                }
                if twins.is_empty() {
                    let receiver = super::keyed::Receiver::Method;
                    impls.extend(keyed_twins(config, receiver, &sigs));
                }
                for sig in sigs.iter().chain(&twins) {
                    items.push(generate_expanded_method(config, sig));
                }
            }
            Member::StaticMethod(m) => {
                if expanded_static_methods.contains(&m.js_name) {
                    continue;
                }
                expanded_static_methods.insert(m.js_name.clone());

                let group = &static_method_groups[&m.js_name];
                let scopes: Vec<ScopeId> = group.iter().map(|m| m.body_scope).collect();
                let base = config.member_base(MemberKind::StaticMethod, &m.js_name);
                unreserve_base(&mut names, &base);
                let spec = super::ir_callables::Callable {
                    js_name: &m.js_name,
                    rust_name: Some(&base),
                    kind: SignatureKind::StaticMethod,
                    module: &module,
                    scopes: &scopes,
                    constructs: None,
                };
                let form = super::ir_callables::Form::Static;
                let sigs = super::ir_callables::build(
                    &spec,
                    ir_site(config, form),
                    &mut names,
                    config.cgctx,
                );
                let twins = config.typed_twins(&spec, form, &sigs, &mut names);
                if twins.is_empty() {
                    let receiver = super::keyed::Receiver::Static;
                    impls.extend(keyed_twins(config, receiver, &sigs));
                }
                for sig in sigs.iter().chain(&twins) {
                    items.push(generate_expanded_static_method(config, sig));
                }
            }
            Member::Getter(g) => {
                unreserve_base(
                    &mut names,
                    &config.member_base(MemberKind::Property, &g.js_name),
                );
                items.push(generate_getter(config, g, &mut names));
            }
            Member::Setter(s) => {
                names.unreserve(&config.setter_name(MemberKind::Property, &s.js_name));
                items.extend(generate_setter(config, s, &mut names));
            }
            Member::StaticGetter(g) => {
                let base = config.member_base(MemberKind::StaticProperty, &g.js_name);
                unreserve_base(&mut names, &base);
                items.push(generate_static_getter(config, g, &mut names));
            }
            Member::StaticSetter(s) => {
                names.unreserve(&config.setter_name(MemberKind::StaticProperty, &s.js_name));
                items.extend(generate_static_setter(config, s, &mut names));
            }
            Member::IndexSignature(_) => unreachable!("not in a model built from the IR"),
        }
    }

    // Build the extern block with optional module attribute
    let wb_extern_attr = CodegenContext::extern_attr(config.cgctx, config.module.as_deref());

    // Re-export the type under its original (un-suffixed) name when collision
    // resolution renamed it. The suffixed name (`Foo_`) is purely an internal
    // disambiguator against the `use js_sys::*` glob inside the surrounding
    // module — it must never leak into the public Rust path consumers see.
    let public_alias = if config.effective_rust_name() != config.rust_name
        && !super::typemap::is_prelude_reserved(&config.rust_name)
    {
        let public = super::typemap::make_ident(&config.rust_name);
        let internal = super::typemap::make_ident(&config.effective_rust_name());
        quote! { pub use #internal as #public; }
    } else {
        quote! {}
    };

    let deref = config.instance_deref();
    quote! {
        #wb_extern_attr
        extern "C" {
            #(#items)*
        }
        #public_alias
        #deref
        #(#impls)*
    }
}

/// The `Display` form of a parameterless `toString(): string`.
struct DisplayToString {
    /// The private extern `Display` calls, when no `try_` form is emitted.
    binding: Option<TokenStream>,
    /// `impl core::fmt::Display`.
    impl_: TokenStream,
}

/// The `IntoIterator` impl of a class, with the private binding it calls
/// when the class has no public one that doesn't catch.
struct IterableImpl {
    binding: Option<TokenStream>,
    impl_: TokenStream,
}

/// A parameterless `toString(): string` is the type's `Display`: an
/// inherent `to_string(&self) -> String` would shadow the blanket
/// `ToString` (clippy's `inherent_to_string`), so it is replaced by
/// `impl Display` and `.to_string()` comes from `ToString`. `fmt` calls the
/// catching form, so a throwing `toString` returns `fmt::Error`.
///
/// The other expansions keep their bindings: the `try_to_string`
/// companion, the `_js_string` variant and the overloads with parameters
/// (`to_string_with_options`). Under `--fallible` the single catching
/// form can't take `to_string` either, so it keeps the `try_` name the
/// default policy gives it. Under `@throws {never}` there is no catching
/// form, and `fmt` calls a private `__to_string` extern instead.
fn display_to_string(
    config: &ClassConfig,
    sigs: &mut Vec<FunctionSignature>,
    names: &mut LocalScope,
) -> Option<DisplayToString> {
    let is_plain_to_string = |sig: &FunctionSignature| {
        sig.js_name == "toString"
            && sig.params.is_empty()
            && sig.form == PromiseForm::Value
            && !sig.js_string_return
            && sig.literal.is_none()
            && matches!(sig.return_type, TypeRef::String)
    };
    let idx = sigs
        .iter()
        .position(|sig| sig.rust_name == "to_string" && is_plain_to_string(sig))?;
    let doc = super::doc_tokens(&sigs[idx].doc);
    if sigs[idx].catch {
        sigs[idx].rust_name = names.declare("try_to_string", Suffix::Snake);
    } else {
        let primary = sigs.remove(idx);
        // `__to_string` stands in when `@throws {never}` leaves no catching form.
        if !sigs.iter().any(|sig| sig.catch && is_plain_to_string(sig)) {
            sigs.insert(
                idx,
                FunctionSignature {
                    rust_name: names.declare("__to_string", Suffix::Snake),
                    catch: true,
                    error_type: None,
                    doc: None,
                    ..primary
                },
            );
        }
    }
    let (idx, caller) = sigs
        .iter()
        .enumerate()
        .find(|(_, sig)| sig.catch && is_plain_to_string(sig))
        .map(|(i, sig)| (i, sig.rust_name.clone()))?;
    let binding = caller.starts_with("__").then(|| {
        let sig = sigs.remove(idx);
        // Private: only `Display` calls it.
        let mut binding: syn::ForeignItemFn = syn::parse2(generate_expanded_method(config, &sig))
            .expect("a method binding parses as a foreign fn");
        binding.vis = syn::Visibility::Inherited;
        quote! { #binding }
    });

    let caller = super::typemap::make_ident(&caller);
    let rust_type = super::typemap::make_ident(&config.effective_rust_name());
    let type_args = config.type_generics_args();
    let generics = config.type_generics_decl();
    let impl_ = quote! {
        #doc
        impl #generics core::fmt::Display for #rust_type #type_args {
            fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
                f.write_str(&self.#caller().map_err(|_| core::fmt::Error)?)
            }
        }
    };
    Some(DisplayToString { binding, impl_ })
}

/// The `_typed` twins of the plain bindings `sigs` of a keyed method
/// ([`super::keyed`]), each in an `impl` of the class.
fn keyed_twins(
    config: &ClassConfig,
    receiver: super::keyed::Receiver,
    sigs: &[FunctionSignature],
) -> Vec<TokenStream> {
    let form = match receiver {
        super::keyed::Receiver::Static => super::ir_callables::Form::Static,
        _ => super::ir_callables::Form::Method,
    };
    let (Some(cgctx), Some(site)) = (config.cgctx, ir_site(config, form)) else {
        return Vec::new();
    };
    let (Some(keyed), None, [owner]) = (&cgctx.keyed, site.module, site.path) else {
        return Vec::new();
    };
    let module = config.from_module();
    let own = |ident: &syn::Ident| config.type_params.iter().any(|tp| ident == &tp.name);
    let this = super::typemap::make_ident(&config.effective_rust_name());
    let decl = config.type_generics_decl();
    let args = config.type_generics_args();
    let twins: Vec<TokenStream> = sigs
        .iter()
        .filter(|sig| sig.literal.is_none())
        .filter_map(|sig| {
            let binding = match receiver {
                super::keyed::Receiver::Static => generate_expanded_static_method(config, sig),
                _ => generate_expanded_method(config, sig),
            };
            let at = super::keyed::At {
                cgctx,
                scope: sig.body_scope,
                module: &module,
            };
            keyed.twin(Some(owner), &sig.js_name, receiver, binding, &own, at)
        })
        .collect();
    if twins.is_empty() {
        return Vec::new();
    }
    vec![quote! {
        impl #decl #this #args {
            #(#twins)*
        }
    }]
}

/// A `[Symbol.iterator]()` makes `&Type` iterable (`for (k, v) in &headers`)
/// over what its bound `iterator()` returns: an `ArrayTuple<(K, V)>` item
/// as the tuple, any other as itself. A throwing `[Symbol.iterator]()` or
/// `next()` rethrows, as `for…of` does.
///
/// The adapter calls only what js-sys has both with and without
/// `js_sys_unstable_apis`, where its own iteration of an `Iterator<T>`
/// differs.
fn into_iterator(
    config: &ClassConfig,
    sigs: &[FunctionSignature],
    names: &mut LocalScope,
) -> Option<IterableImpl> {
    let sig = sigs
        .iter()
        .filter(|sig| {
            sig.js_name == ITERATOR
                && sig.params.is_empty()
                && sig.form == PromiseForm::Value
                && sig.literal.is_none()
        })
        .min_by_key(|sig| sig.catch)?;
    // `into_iter` has no `Result` to return and a caught error may not
    // convert back to the thrown value (`--error-type` asks only for
    // `From<JsValue>`), so a private binding that doesn't catch stands in
    // where every public one does.
    let private = sig.catch.then(|| FunctionSignature {
        rust_name: names.declare("__iterator", Suffix::Snake),
        catch: false,
        error_type: None,
        doc: None,
        ..sig.clone()
    });
    let sig = private.as_ref().unwrap_or(sig);
    let mut binding: syn::ForeignItemFn =
        syn::parse2(generate_expanded_method(config, sig)).ok()?;
    let syn::ReturnType::Type(_, returned) = &binding.sig.output else {
        return None;
    };
    let iter = &**returned;
    // A bare `Iterator` yields `JsValue`.
    let any: syn::Type = syn::parse_quote!(JsValue);
    let elem = type_args(iter, "Iterator")?
        .first()
        .copied()
        .unwrap_or(&any);
    let tuple = match type_args(elem, "ArrayTuple").as_deref() {
        Some([syn::Type::Tuple(tuple)]) => Some(tuple),
        _ => None,
    };

    // Every generic of the binding has to be the type's own: a method
    // parameter would be unconstrained on the impl.
    let own = |ident: &syn::Ident| config.type_params.iter().any(|tp| ident == &tp.name);
    let mut params = Vec::new();
    let mut open = HashSet::new();
    for param in &binding.sig.generics.params {
        match param {
            syn::GenericParam::Type(t) if own(&t.ident) => {
                params.push(quote! { #t });
                open.insert(t.ident.to_string());
            }
            _ => return None,
        }
    }
    let mut predicates: Vec<TokenStream> = binding
        .sig
        .generics
        .where_clause
        .iter()
        .flat_map(|w| w.predicates.iter().map(|p| quote! { #p }))
        .collect();
    // What js-sys asks of a type it reads out of the iterator, stated for
    // the ones naming a parameter: `JsGeneric` without
    // `js_sys_unstable_apis`, `FromWasmAbi` with it.
    let read = tuple.map_or_else(|| vec![elem], |t| t.elems.iter().collect());
    predicates.extend(
        read.into_iter()
            .filter(|t| super::signatures::mentions_param(quote! { #t }, &open))
            .map(|t| {
                quote! { #t: ::wasm_bindgen::JsGeneric + ::wasm_bindgen::convert::FromWasmAbi }
            }),
    );
    let where_clause = (!predicates.is_empty()).then(|| quote! { where #(#predicates),* });

    let item = tuple.map_or_else(|| quote! { #elem }, |t| quote! { #t });
    let into_item = tuple.map(|_| quote! { .into_tuple() });
    let rethrow = quote! { .unwrap_or_else(|e| ::wasm_bindgen::throw_val(e)) };
    let method = &binding.sig.ident;
    let rust_type = super::typemap::make_ident(&config.effective_rust_name());
    let type_args = config.type_generics_args();
    let impl_ = quote! {
        impl<'a, #(#params),*> ::core::iter::IntoIterator for &'a #rust_type #type_args #where_clause {
            type Item = #item;
            type IntoIter = ::core::iter::Scan<
                ::core::iter::Repeat<()>,
                #iter,
                fn(&mut #iter, ()) -> Option<#item>,
            >;
            fn into_iter(self) -> Self::IntoIter {
                ::core::iter::repeat(()).scan(self.#method(), |iter, ()| {
                    let next = iter.next() #rethrow;
                    (!next.done()).then(|| next.value() #into_item)
                })
            }
        }
    };
    let binding = private.is_some().then(|| {
        binding.vis = syn::Visibility::Inherited;
        quote! { #binding }
    });
    Some(IterableImpl { binding, impl_ })
}

/// The type arguments of `ty` when its head is `head`.
fn type_args<'t>(ty: &'t syn::Type, head: &str) -> Option<Vec<&'t syn::Type>> {
    let syn::Type::Path(path) = ty else {
        return None;
    };
    let last = path.path.segments.last().filter(|s| s.ident == head)?;
    let syn::PathArguments::AngleBracketed(args) = &last.arguments else {
        return Some(Vec::new());
    };
    Some(
        args.args
            .iter()
            .filter_map(|arg| match arg {
                syn::GenericArgument::Type(t) => Some(t),
                _ => None,
            })
            .collect(),
    )
}

/// `Parent<A>` as the `Parent::<A>` an attribute takes.
fn turbofish(ty: TokenStream) -> TokenStream {
    let Ok(mut path) = syn::parse2::<syn::TypePath>(ty.clone()) else {
        return ty;
    };
    if let Some(last) = path.path.segments.last_mut() {
        if let syn::PathArguments::AngleBracketed(args) = &mut last.arguments {
            args.colon2_token = Some(Default::default());
        }
    }
    quote! { #path }
}

/// Generate the type declaration:
///
/// ```rust,ignore
/// #[wasm_bindgen(extends = ..., js_name = "FooBar")]
/// #[derive(Debug, Clone, PartialEq, Eq)]
/// pub type FooBar;
/// ```
fn generate_type_decl(config: &ClassConfig) -> TokenStream {
    // If the bare class name collided with a `js_sys` reserved name (e.g.
    // `Global`, `Function`), `CodegenContext::resolve_collisions` chose a
    // suffixed Rust name (`Global_`). The type decl needs to use that
    // renamed identifier so references through `to_syn_type` line up.
    // The original JS-side name still goes through `js_name = "..."` below.
    let rust_name = config
        .cgctx
        .and_then(|ctx| ctx.renamed_locals.get(&config.rust_name).cloned())
        .unwrap_or_else(|| config.rust_name.clone());
    let rust_ident = super::typemap::make_ident(&rust_name);
    let js_name = &config.js_name;

    // Build wasm_bindgen attribute parts
    let mut wb_parts: Vec<TokenStream> = Vec::new();

    let mut has_object = false;
    let instance = config.first_instance();
    let rest = match &instance {
        Some(_) => &config.extends[1.min(config.extends.len())..],
        None => &config.extends[..],
    };
    if let Some(instance) = &instance {
        let instance = turbofish(super::typemap::to_syn_type(
            instance,
            TypePosition::RETURN,
            config.cgctx,
            config.scope,
            &config.from_module(),
        ));
        has_object = true;
        wb_parts.push(quote! { extends = Object });
        wb_parts.push(quote! { extends = #instance });
    }
    for extends in rest {
        let extends_str = extends.to_string();
        // Skip extends that resolve to JsValue (implicit, causes conflicting impls)
        if extends_str == "JsValue" {
            continue;
        }
        if let Some(cgctx) = config.cgctx {
            let uses = cgctx.external_uses.borrow();
            if uses.get(&extends_str).is_some_and(|v| v == "JsValue") {
                continue;
            }
        }
        if extends_str == "Object" {
            has_object = true;
        }
        wb_parts.push(quote! { extends = #extends });
    }
    // Every type extends Object at minimum
    if !has_object {
        wb_parts.push(quote! { extends = Object });
    }
    if instance.is_some() {
        wb_parts.push(quote! { no_deref });
    }

    if config.runtime_class {
        // Emit `js_name` whenever the JS-side class name differs from the Rust
        // ident we'll use — that's true after a collision rename even if the
        // `config.rust_name` (pre-rename) matched `js_name`.
        if super::typemap::needs_js_name(&rust_ident, js_name) {
            wb_parts.push(quote! { js_name = #js_name });
        }

        // Namespace for types inside a JS namespace (e.g., WebAssembly.Module)
        wb_parts.extend(super::js_namespace_attr(&config.js_namespace));
    } else {
        // A type's `js_name` and `js_namespace` only name the class its
        // `instanceof` check tests against (its members are structural), and
        // a shape has no such class: `x instanceof Temporal.RoundingOptions`
        // fails for every value. Any object can carry the shape, so that is
        // what `dyn_into` checks.
        wb_parts.push(quote! { is_type_of = JsValue::is_object });
    }

    let wb_attr = if wb_parts.is_empty() {
        quote! {}
    } else {
        quote! { #[wasm_bindgen(#(#wb_parts),*)] }
    };

    let generics_decl = config.type_generics_decl_with_defaults();

    quote! {
        #wb_attr
        #[derive(Debug, Clone, PartialEq, Eq)]
        pub type #rust_ident #generics_decl;
    }
}

/// Generic-parameter declaration for a method, covering both the
/// type-level parameters referenced in `this: &Foo<T, …>` and any
/// method-only parameters mentioned in arguments or the return type.
/// wasm-bindgen requires the redeclaration even for type-level
/// params (see `js_sys::Array::for_each<T: JsGeneric>` for the
/// canonical pattern).
///
/// Bounds are composed in a fixed order: type-level first
/// (declaration order), then method-local. ABV widening generics
/// (`<Tn: TypedArray>`) don't apply to methods — they're emitted
/// only at the dictionary-factory / setter sites that use
/// [`generate_dictionary_params`].
fn generic_bounds_for_method(config: &ClassConfig, sig: &FunctionSignature) -> Vec<TokenStream> {
    let mut bounds = config.type_param_bounds();
    let sig_tys: Vec<&TypeRef> = sig
        .params
        .iter()
        .map(|p| &p.type_ref)
        .chain(std::iter::once(&sig.return_type))
        .collect();
    bounds.extend(config.local_generic_bounds(sig.body_scope, &sig_tys));
    widen_async_return_param(bounds, config.cgctx, sig)
}

/// An `async fn` resolving to a bare type parameter is converted from
/// the settled `JsValue` by wasm-bindgen's `JsFuture<T>`, which needs
/// `T: FromWasmAbi` on top of `JsGeneric`.
pub(super) fn widen_async_return_param(
    bounds: Vec<TokenStream>,
    cgctx: Option<&CodegenContext<'_>>,
    sig: &FunctionSignature,
) -> Vec<TokenStream> {
    if !sig.is_async() || CodegenContext::generic_mono(cgctx) {
        return bounds;
    }
    let Some(cgctx) = cgctx else {
        return bounds;
    };
    let Some(name) = sig.return_type.as_ident() else {
        return bounds;
    };
    if !matches!(
        cgctx.gctx.scopes.resolve_binding(sig.body_scope, name),
        Some(ts_gen_model::scope::Binding::TypeParam)
    ) {
        return bounds;
    }
    let plain = CodegenContext::type_param_decl(Some(cgctx), name).to_string();
    let ident = super::typemap::make_ident(name);
    bounds
        .into_iter()
        .map(|b| {
            if b.to_string() == plain {
                quote! { #ident: ::wasm_bindgen::JsGeneric + ::wasm_bindgen::convert::FromWasmAbi }
            } else {
                b
            }
        })
        .collect()
}

/// Generate a constructor binding from a resolved signature, and its
/// `_typed` twin when its arguments leave a class parameter open.
fn generate_expanded_constructor(
    config: &ClassConfig,
    sig: &FunctionSignature,
    names: &mut LocalScope,
) -> TokenStream {
    let scope = sig.body_scope;
    // Type parameters the arguments mention — the class's own or the
    // construct signature's. A constructor-level `<T>` of the same
    // name as a class-level one (the `declare var` pattern) binds the
    // class parameter positionally by name.
    let param_tys: Vec<&TypeRef> = sig.params.iter().map(|p| &p.type_ref).collect();
    let mentioned = config.mentioned_type_param_names(scope, &param_tys);
    let class_bounds = config.type_param_bounds();
    let class_bound = |name: &str| {
        let at = config.type_params.iter().position(|tp| tp.name == name);
        at.map(|i| class_bounds[i].clone())
    };
    let open = config
        .type_params
        .iter()
        .any(|tp| !mentioned.contains(&tp.name));
    let return_type = if config.type_params.is_empty() || mentioned.is_empty() {
        sig.return_type.clone()
    } else {
        // An unmentioned parameter's default can name an earlier one
        // (`B = A`), so each default is read against the arguments chosen
        // so far: the mentioned parameter itself, else its own default.
        let mut chosen: HashMap<&str, TypeRef> = HashMap::new();
        let mut args = Vec::with_capacity(config.type_params.len());
        for tp in config.type_params.iter() {
            let arg = if mentioned.contains(&tp.name) {
                TypeRef::ident(tp.name.clone())
            } else {
                config.type_param_default_ref(tp, &chosen)
            };
            chosen.insert(&tp.name, arg.clone());
            args.push(arg);
        }
        TypeRef::generic(config.rust_name.clone(), args)
    };
    // A constructor only binds the type parameters its own arguments
    // mention; the rest are instantiated at their defaults in the return
    // type so `Foo::new()` needs no turbofish.
    let bounds: Vec<TokenStream> = mentioned
        .iter()
        .map(|n| class_bound(n).unwrap_or_else(|| CodegenContext::type_param_decl(config.cgctx, n)))
        .collect();
    let plain = constructor_binding(config, sig, &sig.rust_name, &return_type, bounds);
    if !open {
        return plain;
    }

    let typed_return = TypeRef::generic(
        config.rust_name.clone(),
        config
            .type_params
            .iter()
            .map(|tp| TypeRef::ident(tp.name.clone()))
            .collect(),
    );
    let mut bounds = class_bounds.clone();
    bounds.extend(config.local_generic_bounds(scope, &param_tys));
    let typed = |n: &str| format!("{n}_typed");
    let typed = match &sig.literal {
        // The twin passes the literals too.
        Some(spec) => {
            let spec = spec.twin(names, &typed);
            let twin = FunctionSignature {
                rust_name: spec.arms[0].1.clone(),
                literal: Some(spec),
                ..sig.clone()
            };
            constructor_binding(config, &twin, &twin.rust_name, &typed_return, bounds)
        }
        None => {
            let name = names.declare(&typed(&sig.rust_name), Suffix::Snake);
            constructor_binding(config, sig, &name, &typed_return, bounds)
        }
    };
    quote! {
        #plain
        #typed
    }
}

/// One binding of the constructor `sig`, returning the class as
/// `return_type` instantiates it.
fn constructor_binding(
    config: &ClassConfig,
    sig: &FunctionSignature,
    rust_name: &str,
    return_type: &TypeRef,
    mut bounds: Vec<TokenStream>,
) -> TokenStream {
    let rust_ident = super::typemap::make_ident(rust_name);
    let scope = sig.body_scope;
    let doc = super::doc_tokens(&sig.doc);
    let has_variadic = sig.params.last().is_some_and(|p| p.variadic);
    // Constructors return the constructed type, wrapped in `Result` when
    // `catch` (the default; `@throws {never}` opts out).
    // The class is named from its own body, wherever the params resolve.
    let ret = to_return_type(
        return_type,
        sig.catch,
        &sig.form,
        sig.js_string_return,
        sig.error_type.as_ref(),
        config.cgctx,
        config.scope,
        &config.from_module(),
    );

    let mut wb_parts = vec![quote! { constructor }];
    wb_parts.extend(config.js_class_parts());
    if has_variadic {
        wb_parts.push(quote! { variadic });
    }
    if sig.catch {
        wb_parts.push(quote! { catch });
    }

    let params = generate_callable_params(
        &sig.params,
        config.cgctx,
        scope,
        &config.from_module(),
        &mut bounds,
    );
    let generics = render_generic_bounds(&bounds);

    let literal = super::inline_wrappers::literal_attr(sig);
    let buffer_read = super::inline_wrappers::buffer_result_attr(sig, config.cgctx);
    quote! {
        #doc
        #literal
        #buffer_read
        #[wasm_bindgen(#(#wb_parts),*)]
        pub fn #rust_ident #generics (#params) -> #ret;
    }
}

/// Generate an instance method binding from an expanded signature.
fn generate_expanded_method(config: &ClassConfig, sig: &FunctionSignature) -> TokenStream {
    let rust_ident = super::typemap::make_ident(&sig.rust_name);
    let this_type = super::typemap::make_ident(&config.effective_rust_name());
    // Method-local type parameters live in `sig.body_scope`; resolve
    // names through that scope so `T` (etc.) lowers to a bare ident
    // rather than slipping through to `emit_type_name`.
    let method_scope = sig.body_scope;
    let mut bounds = generic_bounds_for_method(config, sig);
    let params = generate_callable_params(
        &sig.params,
        config.cgctx,
        method_scope,
        &config.from_module(),
        &mut bounds,
    );
    let doc = super::doc_tokens(&sig.doc);
    let has_variadic = sig.params.last().is_some_and(|p| p.variadic);

    let mut wb_parts: Vec<TokenStream> = vec![quote! { method }];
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

    let ret_ty = to_return_type(
        &sig.return_type,
        sig.catch,
        &sig.form,
        sig.js_string_return,
        sig.error_type.as_ref(),
        config.cgctx,
        method_scope,
        &config.from_module(),
    );
    let ret = if is_void_return(&sig.return_type) && !sig.catch {
        quote! {}
    } else {
        quote! { -> #ret_ty }
    };

    let async_kw = sig.is_async().then(|| quote! { async });

    let method_generics = render_generic_bounds(&bounds);
    let this_generics = config.type_generics_args();

    let literal = super::inline_wrappers::literal_attr(sig);
    let buffer_read = super::inline_wrappers::buffer_result_attr(sig, config.cgctx);
    quote! {
        #doc
        #literal
        #buffer_read
        #[wasm_bindgen(#(#wb_parts),*)]
        pub #async_kw fn #rust_ident #method_generics (this: &#this_type #this_generics, #params) #ret;
    }
}

/// Generate a static method binding from an expanded signature.
fn generate_expanded_static_method(config: &ClassConfig, sig: &FunctionSignature) -> TokenStream {
    let rust_ident = super::typemap::make_ident(&sig.rust_name);
    let class_ident = super::typemap::make_ident(&config.effective_rust_name());
    let scope = sig.body_scope;
    // Static methods have no `this`, so type-level parameters are only
    // declared when the signature mentions them.
    let sig_tys: Vec<&TypeRef> = sig
        .params
        .iter()
        .map(|p| &p.type_ref)
        .chain(std::iter::once(&sig.return_type))
        .collect();
    let mut bounds: Vec<TokenStream> = config
        .mentioned_type_params(scope, &sig_tys)
        .iter()
        .map(|n| CodegenContext::type_param_decl(config.cgctx, n))
        .collect();
    bounds.extend(config.local_generic_bounds(scope, &sig_tys));
    let mut bounds = widen_async_return_param(bounds, config.cgctx, sig);
    let params = generate_callable_params(
        &sig.params,
        config.cgctx,
        scope,
        &config.from_module(),
        &mut bounds,
    );
    let doc = super::doc_tokens(&sig.doc);
    let has_variadic = sig.params.last().is_some_and(|p| p.variadic);

    let mut wb_parts: Vec<TokenStream> = vec![quote! { static_method_of = #class_ident }];
    wb_parts.extend(config.js_class_parts());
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

    let ret_ty = to_return_type(
        &sig.return_type,
        sig.catch,
        &sig.form,
        sig.js_string_return,
        sig.error_type.as_ref(),
        config.cgctx,
        scope,
        &config.from_module(),
    );
    let ret = if is_void_return(&sig.return_type) && !sig.catch {
        quote! {}
    } else {
        quote! { -> #ret_ty }
    };

    let async_kw = sig.is_async().then(|| quote! { async });

    let generics = render_generic_bounds(&bounds);

    let literal = super::inline_wrappers::literal_attr(sig);
    let buffer_read = super::inline_wrappers::buffer_result_attr(sig, config.cgctx);
    quote! {
        #doc
        #literal
        #buffer_read
        #[wasm_bindgen(#(#wb_parts),*)]
        pub #async_kw fn #rust_ident #generics (#params) #ret;
    }
}

/// Generate an instance getter binding.
fn generate_getter(
    config: &ClassConfig,
    getter: &GetterMember,
    names: &mut LocalScope,
) -> TokenStream {
    let this_type = super::typemap::make_ident(&config.effective_rust_name());
    let doc = super::doc_tokens(&getter.doc);

    let candidate = public_rust_name(&config.member_base(MemberKind::Property, &getter.js_name));
    let rust_name = names.declare(&candidate, Suffix::Snake);
    let rust_ident = super::typemap::make_ident(&rust_name);

    let lowered_ty = getter.type_ref.clone();
    let form = super::ir_callables::Form::Get;
    let site = ir_site(config, form);
    let lowered_ty = match config
        .inherited_assoc(&getter.js_name, form, getter.scope, false)
        .or_else(|| {
            super::ir_callables::accessor(config.cgctx, site, &getter.js_name, getter.scope)
        })
        .or_else(|| config.inherited_assoc(&getter.js_name, form, getter.scope, true))
    {
        Some(t) => t,
        None if super::ir_callables::unread(config.cgctx, site, &getter.js_name, getter.scope) => {
            return TokenStream::new();
        }
        None => lowered_ty,
    };
    // Top-level erasing-union return synthesises a dynamic-union
    // enum (see [`ReturnAnchor`]). For getters the anchor is the
    // property name itself — no `Return` infix.
    let getter_type = super::typemap::to_getter_return_type(
        &lowered_ty,
        config.cgctx,
        getter.scope,
        &config.from_module(),
    );

    let mut wb_parts: Vec<TokenStream> = vec![quote! { method }, quote! { getter }];
    if super::typemap::needs_js_name(&rust_ident, &getter.js_name) {
        let js_name = &getter.js_name;
        wb_parts.push(quote! { js_name = #js_name });
    }
    let error_ty = getter_error_type(
        config,
        (&getter.js_name, getter.scope),
        super::ir_callables::Form::Get,
    );
    if error_ty.is_some() {
        wb_parts.push(quote! { catch });
    }
    let getter_type = wrap_getter_result(getter_type, error_ty.as_ref());

    // Thread the type's generic parameters through the binding so a
    // generic dictionary's getter (e.g. `value(): T` on
    // `Foo<T>`) compiles. The getter's own return type may also
    // mention bare type params — fold those in alongside type-level
    // ones via `local_generic_bounds`.
    let mut bounds = config.type_param_bounds();
    bounds.extend(config.local_generic_bounds(getter.scope, &[&lowered_ty]));
    let fn_generics = render_generic_bounds(&bounds);
    let this_generics = config.type_generics_args();

    let source_name = &getter.js_name;
    let catch = error_ty.is_some().then(|| quote! { , catch });
    let js_string_variant =
        getter_js_string_variant(config, &lowered_ty, getter.scope, &rust_name, names).map(
            |(js_ident, js_type)| {
                let js_type = wrap_getter_result(js_type, error_ty.as_ref());
                quote! {
                    #doc
                    #[wasm_bindgen(method, getter, js_name = #source_name #catch)]
                    pub fn #js_ident #fn_generics (this: &#this_type #this_generics) -> #js_type;
                }
            },
        );

    let buffer_read =
        super::inline_wrappers::buffer_read_attr(&lowered_ty, config.cgctx, getter.scope);
    quote! {
        #doc
        #buffer_read
        #[wasm_bindgen(#(#wb_parts),*)]
        pub fn #rust_ident #fn_generics (this: &#this_type #this_generics) -> #getter_type;
        #js_string_variant
    }
}

/// A getter annotated `@throws {X}` is the one accessor form that
/// catches; the `Result` error is `X` resolved like any `@throws` type.
/// What a getter throws is the IR's.
fn getter_error_type(
    config: &ClassConfig,
    (js_name, scope): (&str, ScopeId),
    form: super::ir_callables::Form,
) -> Option<TokenStream> {
    let throws = config
        .cgctx
        .zip(ir_site(config, form))
        .and_then(|(c, site)| c.ir.as_ref()?.getter_throws(c.gctx, &site, js_name, scope))?;
    throws.as_type().map(|ty| {
        super::typemap::error_type_tokens(
            Some(ty),
            config.cgctx,
            config.scope,
            &config.from_module(),
        )
    })
}

fn wrap_getter_result(ty: TokenStream, error_ty: Option<&TokenStream>) -> TokenStream {
    match error_ty {
        Some(err) => quote! { Result<#ty, #err> },
        None => ty,
    }
}

/// Ident and return type for a getter's additive `_js_string` variant, when
/// per-monomorphization mode is on and the getter type has a string leaf.
/// Instance and static getters differ only in attribute and receiver, which
/// callers supply.
fn getter_js_string_variant(
    config: &ClassConfig,
    ty: &TypeRef,
    scope: ScopeId,
    rust_name: &str,
    names: &mut LocalScope,
) -> Option<(syn::Ident, TokenStream)> {
    let ctx = config.cgctx.filter(|ctx| {
        ctx.experimental_generic_mono
            && (super::typemap::has_mono_js_string_return(ty, ctx, scope)
                || super::typemap::is_mono_string_list_return(ty, ctx, scope))
    })?;
    let js_name = names.declare(&format!("{rust_name}_js_string"), Suffix::Snake);
    let js_type =
        super::typemap::to_mono_js_string_return_type(ty, ctx, scope, &config.from_module());
    Some((super::typemap::make_ident(&js_name), js_type))
}

/// The bindings of the setter of the property `js_name`, from the IR's
/// `set` overloads of it.
fn setter_signatures(
    config: &ClassConfig,
    form: super::ir_callables::Form,
    js_name: &str,
    scope: ScopeId,
    warn: bool,
    names: &mut LocalScope,
) -> Vec<FunctionSignature> {
    use super::ir_callables::{Callable, Form, Setter};
    let (kind, signature) = match form {
        Form::StaticSet => (MemberKind::StaticProperty, SignatureKind::StaticSetter),
        _ => (MemberKind::Property, SignatureKind::Setter),
    };
    let site = ir_site(config, form);
    // A parent's, at this type's instantiation of it, which the parent's
    // setter takes.
    let writes = config
        .inherited_assoc(js_name, form, scope, false)
        .or_else(|| {
            let c = config.cgctx.filter(|c| c.experimental_generic_mono)?;
            let declared = c.ir.as_ref()?.declares(c.gctx, &site?, js_name, scope);
            (!declared)
                .then(|| config.inherited_assoc(js_name, form, scope, true))
                .flatten()
        });
    // An inherited member's associated type reads through this type's
    // parameter.
    let scope = match &writes {
        Some(t) if config.reads_assoc(t) => config.scope,
        _ => scope,
    };
    let setter_name = config.setter_name(kind, js_name);
    super::ir_callables::build_setter(
        &Callable {
            js_name,
            rust_name: Some(&setter_name),
            kind: signature,
            module: &config.from_module(),
            scopes: &[scope],
            constructs: None,
        },
        site,
        Setter {
            writes: writes.as_ref(),
            warn,
        },
        names,
        config.cgctx,
    )
}

/// Generate instance setter bindings, one per binding of its IR overloads.
fn generate_setter(
    config: &ClassConfig,
    setter: &SetterMember,
    names: &mut LocalScope,
) -> Vec<TokenStream> {
    use super::ir_callables::Form;
    let sigs = setter_signatures(
        config,
        Form::Set,
        &setter.js_name,
        setter.scope,
        true,
        names,
    );
    setter_items(config, &setter.js_name, &sigs, true)
}

/// The extern items of an instance setter's bindings: `public`, or for
/// the factories of its dictionary alone.
fn setter_items(
    config: &ClassConfig,
    js_name: &str,
    sigs: &[FunctionSignature],
    public: bool,
) -> Vec<TokenStream> {
    let this_type = super::typemap::make_ident(&config.effective_rust_name());
    let this_generics = config.type_generics_args();
    let vis = public.then(|| quote! { pub });
    sigs.iter()
        .map(|sig| {
            let rust_ident = super::typemap::make_ident(&sig.rust_name);
            let DictionaryParams {
                bounds: abv_bounds,
                extern_params,
                ..
            } = generate_dictionary_params(
                &sig.params,
                config.cgctx,
                sig.body_scope,
                &config.from_module(),
            );

            // Type-level first, then method-local (collected from
            // setter param types), then ABV widening bounds. The
            // first two share a JsGeneric bound; the third uses
            // `js_sys::TypedArray`. Composing them in this order
            // keeps method/getter/setter generics aligned.
            let mut bounds = config.type_param_bounds();
            let sig_tys: Vec<&TypeRef> = sig.params.iter().map(|p| &p.type_ref).collect();
            bounds.extend(config.local_generic_bounds(sig.body_scope, &sig_tys));
            bounds.extend(abv_bounds);
            let fn_generics = render_generic_bounds(&bounds);

            let mut wb_parts: Vec<TokenStream> = vec![quote! { method }, quote! { setter }];
            if super::typemap::needs_js_name(&rust_ident, &format!("set_{js_name}")) {
                wb_parts.push(quote! { js_name = #js_name });
            }

            let doc = super::doc_tokens(&sig.doc);
            quote! {
                #doc
                #[wasm_bindgen(#(#wb_parts),*)]
                #vis fn #rust_ident #fn_generics (this: &#this_type #this_generics, #extern_params);
            }
        })
        .collect()
}

/// Generate a static getter binding.
fn generate_static_getter(
    config: &ClassConfig,
    getter: &StaticGetterMember,
    names: &mut LocalScope,
) -> TokenStream {
    let class_ident = super::typemap::make_ident(&config.effective_rust_name());
    let doc = super::doc_tokens(&getter.doc);

    let candidate =
        public_rust_name(&config.member_base(MemberKind::StaticProperty, &getter.js_name));
    let rust_name = names.declare(&candidate, Suffix::Snake);
    let rust_ident = super::typemap::make_ident(&rust_name);

    let lowered_ty = getter.type_ref.clone();
    let form = super::ir_callables::Form::StaticGet;
    let site = ir_site(config, form);
    let lowered_ty = match config
        .inherited_assoc(&getter.js_name, form, getter.scope, false)
        .or_else(|| {
            super::ir_callables::accessor(config.cgctx, site, &getter.js_name, getter.scope)
        })
        .or_else(|| config.inherited_assoc(&getter.js_name, form, getter.scope, true))
    {
        Some(t) => t,
        None if super::ir_callables::unread(config.cgctx, site, &getter.js_name, getter.scope) => {
            return TokenStream::new();
        }
        None => lowered_ty,
    };
    let getter_type = super::typemap::to_getter_return_type(
        &lowered_ty,
        config.cgctx,
        getter.scope,
        &config.from_module(),
    );

    let mut wb_parts: Vec<TokenStream> = vec![quote! { static_method_of = #class_ident }];
    wb_parts.extend(config.js_class_parts());
    wb_parts.push(quote! { getter });
    if super::typemap::needs_js_name(&rust_ident, &getter.js_name) {
        let js_name = &getter.js_name;
        wb_parts.push(quote! { js_name = #js_name });
    }
    let error_ty = getter_error_type(
        config,
        (&getter.js_name, getter.scope),
        super::ir_callables::Form::StaticGet,
    );
    if error_ty.is_some() {
        wb_parts.push(quote! { catch });
    }
    let getter_type = wrap_getter_result(getter_type, error_ty.as_ref());

    // Static getters take no receiver, so no `this` generic args
    // need plumbing — but the bounds still need redeclaring on the
    // `fn` for any type params mentioned by the return type.
    let mut bounds = config.type_param_bounds();
    bounds.extend(config.local_generic_bounds(getter.scope, &[&lowered_ty]));
    let fn_generics = render_generic_bounds(&bounds);

    let source_name = &getter.js_name;
    let js_class = config.js_class_parts();
    let catch = error_ty.is_some().then(|| quote! { , catch });
    let js_string_variant = getter_js_string_variant(
        config,
        &lowered_ty,
        getter.scope,
        &rust_name,
        names,
    )
    .map(|(js_ident, js_type)| {
        let js_type = wrap_getter_result(js_type, error_ty.as_ref());
        quote! {
            #doc
            #[wasm_bindgen(static_method_of = #class_ident, #(#js_class,)* getter, js_name = #source_name #catch)]
            pub fn #js_ident #fn_generics () -> #js_type;
        }
    });

    let buffer_read =
        super::inline_wrappers::buffer_read_attr(&lowered_ty, config.cgctx, getter.scope);
    quote! {
        #doc
        #buffer_read
        #[wasm_bindgen(#(#wb_parts),*)]
        pub fn #rust_ident #fn_generics () -> #getter_type;
        #js_string_variant
    }
}

/// Generate static setter bindings, one per binding of its IR overloads.
fn generate_static_setter(
    config: &ClassConfig,
    setter: &StaticSetterMember,
    names: &mut LocalScope,
) -> Vec<TokenStream> {
    let class_ident = super::typemap::make_ident(&config.effective_rust_name());
    let form = super::ir_callables::Form::StaticSet;
    let sigs = setter_signatures(config, form, &setter.js_name, setter.scope, true, names);

    sigs.iter()
        .map(|sig| {
            let rust_ident = super::typemap::make_ident(&sig.rust_name);
            let DictionaryParams {
                bounds: abv_bounds,
                extern_params,
                ..
            } = generate_dictionary_params(
                &sig.params,
                config.cgctx,
                sig.body_scope,
                &config.from_module(),
            );

            // Static setters don't take a `this` receiver, so the
            // type's generic args don't propagate into the parameter
            // list, but the bounds must still be redeclared on the
            // `fn` when the setter param mentions them. ABV bounds
            // last (see [`generate_setter`]).
            let mut bounds = config.type_param_bounds();
            let sig_tys: Vec<&TypeRef> = sig.params.iter().map(|p| &p.type_ref).collect();
            bounds.extend(config.local_generic_bounds(sig.body_scope, &sig_tys));
            bounds.extend(abv_bounds);
            let fn_generics = render_generic_bounds(&bounds);

            let mut wb_parts: Vec<TokenStream> = vec![quote! { static_method_of = #class_ident }];
            wb_parts.extend(config.js_class_parts());
            wb_parts.push(quote! { setter });
            if super::typemap::needs_js_name(&rust_ident, &format!("set_{}", setter.js_name)) {
                let js_name = &setter.js_name;
                wb_parts.push(quote! { js_name = #js_name });
            }

            let doc = super::doc_tokens(&sig.doc);
            quote! {
                #doc
                #[wasm_bindgen(#(#wb_parts),*)]
                pub fn #rust_ident #fn_generics (#extern_params);
            }
        })
        .collect()
}

// ─── Helpers ─────────────────────────────────────────────────────────

/// Convert concrete params to `fn` parameter token stream.
/// Classification over the interface's own and inherited members: an
/// interface declaring nothing of its own but extending dictionaries
/// (`type EmailMessageBuilder = EmailReplyMessageBuilder & EmailDestinations`)
/// is a dictionary; one extending a class-like parent is class-like.
pub(crate) fn effective_classification(
    decl: &InterfaceDecl,
    cgctx: Option<&CodegenContext<'_>>,
) -> InterfaceClassification {
    if decl.extends.is_empty() {
        return decl.classification.clone();
    }
    let inherited = inherited_members(&decl.extends, cgctx);
    let members = inherit_into(inherited.first_chain, &inherited.beyond_first);
    let members = inherit_into(members, &decl.members);
    ts_gen_model::ir::classify_interface(&members)
}

/// Members a type inherits through `extends`, with the parents' type
/// parameters substituted by the arguments the `extends` clause passes.
struct Inherited {
    /// From the first parent and its ancestors. wasm-bindgen derefs to
    /// the first `extends =` target, so these are reachable without
    /// re-declaring them.
    first_chain: Vec<Member>,
    /// The instance members of every other parent (and their ancestors).
    /// Only `AsRef` reaches those, so the child declares them itself.
    beyond_first: Vec<Member>,
}

fn inherited_members(
    extends: &[ts_gen_model::ir::Heritage],
    cgctx: Option<&CodegenContext<'_>>,
) -> Inherited {
    let mut out = Inherited {
        first_chain: Vec::new(),
        beyond_first: Vec::new(),
    };
    let Some(c) = cgctx else {
        return out;
    };
    for (i, parent) in extends.iter().enumerate() {
        let mut members = Vec::new();
        let mut visited = HashSet::new();
        collect_parent_members(
            &parent.type_ref,
            c,
            parent.scope,
            &mut members,
            &mut visited,
        );
        if i == 0 {
            out.first_chain = members;
        } else {
            // `extends` inherits instance members only. A class parent's
            // constructor and statics belong to its own JS global, and
            // re-declared on the child they would call the child's name.
            members
                .retain(|m| matches!(m, Member::Getter(_) | Member::Setter(_) | Member::Method(_)));
            extend_missing(&mut out.beyond_first, members);
        }
    }
    out
}

/// Append the members of `later` whose key no earlier sibling parent
/// already provides: siblings in `extends` order, first wins.
fn extend_missing(members: &mut Vec<Member>, later: Vec<Member>) {
    let present: HashSet<_> = members.iter().map(ts_gen_model::ir::member_key).collect();
    members.extend(
        later
            .into_iter()
            .filter(|m| !present.contains(&ts_gen_model::ir::member_key(m))),
    );
}

/// `inherited` followed by `own`, dropping inherited members that `own`
/// redeclares. Overloads share a key, so `own` is appended whole rather
/// than merged entry by entry.
fn inherit_into(inherited: Vec<Member>, own: &[Member]) -> Vec<Member> {
    let own_keys: HashSet<_> = own.iter().map(ts_gen_model::ir::member_key).collect();
    let mut members: Vec<Member> = inherited
        .into_iter()
        .filter(|m| !own_keys.contains(&ts_gen_model::ir::member_key(m)))
        .collect();
    members.extend(own.iter().cloned());
    members
}

fn collect_parent_members(
    parent: &TypeRef,
    c: &CodegenContext<'_>,
    scope: ScopeId,
    out: &mut Vec<Member>,
    visited: &mut HashSet<ts_gen_model::context::TypeId>,
) {
    let TypeRef::Reference {
        segments,
        generic_args,
    } = parent
    else {
        return;
    };
    let Some(id) = c.gctx.resolve_path(scope, &segments.join(".")) else {
        return;
    };
    if !visited.insert(id) {
        return;
    }
    let (type_params, parent_extends, members, body) = match &c.gctx.get_type(id).kind {
        TypeKind::Interface(i) => (&i.type_params, i.extends.clone(), &i.members, i.body_scope),
        TypeKind::Class(k) => (
            &k.type_params,
            k.extends.iter().cloned().collect(),
            &k.members,
            k.body_scope,
        ),
        _ => return,
    };
    let map: HashMap<String, TypeRef> = type_params
        .iter()
        .enumerate()
        .map(|(i, tp)| {
            let arg = generic_args
                .get(i)
                .cloned()
                .or_else(|| tp.default.clone())
                .unwrap_or(TypeRef::Any);
            (tp.name.clone(), arg)
        })
        .collect();
    // Ancestors first so a parent's redeclaration overrides theirs.
    let mut ancestors = Vec::new();
    for grand in &parent_extends {
        collect_parent_members(
            &grand.type_ref.substitute(&map),
            c,
            grand.scope,
            &mut ancestors,
            visited,
        );
    }
    let own: Vec<Member> = members
        .iter()
        .map(|m| {
            let m = project_member(m, body, &map, c, scope).substitute(&map);
            // A method without its own `<T>` resolves everything in the
            // child's scope once the parent's parameters are substituted.
            match m {
                Member::Method(mut mm) if mm.type_params.is_empty() => {
                    mm.body_scope = scope;
                    Member::Method(mm)
                }
                other => other,
            }
        })
        .collect();
    let members = inherit_into(ancestors, &own);
    *out = inherit_into(std::mem::take(out), &members);
}

/// `m` with each projection of a parameter the child binds to literals,
/// beside other members, read at them: `"auto" | PluralizeUnit<Units>`
/// inherited at `DateUnit` is the literals `DateUnit` maps to, beside
/// `"auto"`.
fn project_member(
    m: &Member,
    owner: ScopeId,
    map: &HashMap<String, TypeRef>,
    c: &CodegenContext<'_>,
    scope: ScopeId,
) -> Member {
    let project = |t: &TypeRef| -> TypeRef {
        let members = match t {
            TypeRef::Union(u) => u.members().to_vec(),
            t => vec![t.clone()],
        };
        // A lone projection reads as the alias's instance, which the parse
        // names.
        let values = members
            .iter()
            .filter(|m| !matches!(m, TypeRef::Null | TypeRef::Undefined))
            .count();
        if values < 2 {
            return t.clone();
        }
        let mut out = Vec::with_capacity(members.len());
        for m in members {
            let Some(p) = c.gctx.projections.get(&(owner, m.format_ts())) else {
                out.push(m);
                continue;
            };
            let Some(arg) = map.get(&p.param) else {
                return t.clone();
            };
            let mut lits = Vec::new();
            if !string_literals(arg, c, scope, &mut lits) {
                return t.clone();
            }
            for (lit, to) in &p.literals {
                if lits.contains(lit) {
                    out.extend(to.iter().map(|s| TypeRef::StringLiteral(s.clone())));
                }
            }
        }
        TypeRef::union(out)
    };
    match m {
        Member::Getter(g) => Member::Getter(ts_gen_model::ir::GetterMember {
            type_ref: project(&g.type_ref),
            ..g.clone()
        }),
        Member::Setter(st) => Member::Setter(ts_gen_model::ir::SetterMember {
            type_ref: project(&st.type_ref),
            ..st.clone()
        }),
        m => m.clone(),
    }
}

/// The string literals `t` is, through aliases and string enums, or
/// `false` when it is more.
fn string_literals(
    t: &TypeRef,
    c: &CodegenContext<'_>,
    scope: ScopeId,
    out: &mut Vec<String>,
) -> bool {
    match t {
        TypeRef::StringLiteral(s) => {
            out.push(s.clone());
            true
        }
        TypeRef::Union(u) => u
            .members()
            .iter()
            .all(|m| string_literals(m, c, scope, out)),
        TypeRef::Reference { .. } if t.as_ident().is_some() => {
            let Some(id) = c.gctx.resolve_path(scope, t.as_ident().unwrap()) else {
                return false;
            };
            match &c.gctx.get_type(id).kind {
                TypeKind::StringEnum(e) => {
                    out.extend(e.variants.iter().map(|v| v.js_value.clone()));
                    true
                }
                TypeKind::TypeAlias(a) => string_literals(&a.target, c, a.body_scope, out),
                _ => false,
            }
        }
        _ => false,
    }
}

/// Lower the `extends` parents of a declaration. A parent that erases to
/// `JsValue` is dropped rather than replaced: `JsValue` is implicit, and
/// a stand-in `Object` would take the first slot, which wasm-bindgen
/// makes the `Deref` target. `Object` closes the list when nothing else
/// does.
fn extends_list(
    parents: &[ts_gen_model::ir::Heritage],
    cgctx: Option<&CodegenContext<'_>>,
    from_module: &ModuleContext,
) -> Vec<TokenStream> {
    let mut out: Vec<TokenStream> = Vec::new();
    for ts_gen_model::ir::Heritage {
        type_ref: parent,
        scope,
    } in parents
    {
        let TypeRef::Reference { segments, .. } = parent else {
            if let Some(ctx) = cgctx {
                ctx.warn(format!(
                    "unsupported extends type `{}`, ignored",
                    parent.format_ts()
                ));
            }
            continue;
        };
        // The attribute takes a bare path, so a generic parent is named
        // without its arguments.
        let tokens = super::typemap::to_syn_type(
            &TypeRef::Reference {
                segments: segments.clone(),
                generic_args: Vec::new(),
            },
            TypePosition::ARGUMENT.to_inner(),
            cgctx,
            *scope,
            from_module,
        );
        // Two declarations' clauses can name one parent.
        let rendered = tokens.to_string();
        if rendered == "JsValue" || out.iter().any(|t| t.to_string() == rendered) {
            continue;
        }
        out.push(tokens);
    }
    if out.is_empty() {
        out.push(quote! { Object });
    }
    out
}

#[cfg(test)]
mod tests {
    /// The factories of the dictionary `ty` in the Rust of the IR `src`.
    fn factories(src: &str, ty: &str) -> Vec<String> {
        let ir = ts_gen_abi::text::parse(src).expect("the IR parses");
        let options = crate::GenerateOptions::default();
        let (rust, _) = crate::generate_from_ir(ir, None, |_| {}, &options).expect("generates");
        let rust: String = rust.split_whitespace().collect();
        let made = format!("->{ty}{{");
        let factory = |f: &str| f.split_once(&made).map(|(sig, _)| sig.to_string());
        rust.split("pubfn").filter_map(factory).collect()
    }

    #[test]
    fn a_dictionary_has_the_factories_its_constructors_state() {
        let src = r#"ir 1;
type Code = "a" | "b";
interface Toggle {
  @js(object = { mode = mode })
  new(mode: "x" | "y");
  @js(object = { mode = true })
  new();
  get mode(): bool | "x" | "y";
  set mode(value: "x" | "y");
  @js(name = "mode", args = (true))
  set modeTrue();
}
interface Repeated {
  @js(object = { code = code })
  new(code: Code);
  @js(object = { code = "a" })
  new();
  get code(): Code;
  set code(value: Code);
  @js(name = "code", args = ("a"))
  set codeA();
}
interface Digits {
  @js(object = { digits = digits })
  new(digits: f64);
  @js(object = { digits = "auto" })
  new();
  get digits(): "auto" | f64;
  set digits(value: f64);
  @js(name = "digits", args = ("auto"))
  set digitsAuto();
}
interface Mixed {
  @js(object = { mode = mode })
  new(mode: f64);
  @js(object = { mode = mode })
  new(mode: "x" | "y");
  @js(object = { mode = false })
  new();
  get mode(): "x" | "y" | f64 | bool;
  set mode(value: f64);
  set mode(value: "x" | "y");
  @js(name = "mode", args = (false))
  set modeFalse();
}
interface Boxed {
  @js(object = { code = code, maybe = maybe })
  new(code: Code, maybe: Code!);
  @js(object = { code = code, maybe = 1 })
  new(code: Code);
  @js(object = { code = 1, maybe = maybe })
  new(maybe: Code!);
  @js(object = { code = 1, maybe = 1 })
  new();
  get code(): Code | f64;
  set code(value: Code);
  @js(name = "code", args = (1))
  set code1();
  get maybe(): (Code | f64)!;
  set maybe(value: Code!);
  @js(name = "maybe", args = (1))
  set maybe1();
}
"#;
        assert_eq!(factories(src, "Toggle"), ["new(mode:XOrY)", "new_true()"]);
        assert_eq!(factories(src, "Repeated"), ["new(code:Code)", "new_a()"]);
        assert_eq!(factories(src, "Digits"), ["new(digits:f64)", "new_auto()"]);
        assert_eq!(
            factories(src, "Mixed"),
            ["new(mode:f64)", "new_with_x_or_y(mode:XOrY)", "new_false()"]
        );
        assert_eq!(
            factories(src, "Boxed"),
            [
                "new(code:Code,maybe:Code)",
                "new_with_null(code:Code)",
                "new_1(code:Code)",
                "new_1_with_maybe(maybe:Code)",
                "new_1_with_null()",
                "new_1_1()"
            ]
        );
    }
}
