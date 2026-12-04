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
    build_signatures, generate_callable_params, generate_dictionary_params, is_void_return,
    public_rust_name, render_generic_bounds, CallableSpec, ConcreteParam, DictionaryParams,
    FunctionSignature, Overload, SignatureKind,
};
use crate::typemap::{to_return_type, CodegenContext, TypePosition};
use ts_gen::ir::{
    ClassDecl, GetterMember, InterfaceClassification, InterfaceDecl, Member, MethodMember,
    ModuleContext, SetterMember, StaticGetterMember, StaticMethodMember, StaticSetterMember,
    TypeKind, TypeRef,
};
use ts_gen::parse::scope::ScopeId;
use ts_gen::util::naming::{naming_priority, to_snake_case, LocalScope, Suffix};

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
    /// Whether this is an abstract class (skip constructor).
    is_abstract: bool,
    /// Whether a JS constructor of this name exists at runtime, so
    /// `instanceof` can test for it: true for a class (including one merged
    /// from an interface and its `declare var`), false for an interface or
    /// a discriminated union, which only describe a shape.
    runtime_class: bool,
    /// Members to generate.
    members: Vec<Member>,
    /// See [`member_names`].
    member_names: MemberNames,
    /// Type parameters declared on the type itself (`<T, U, …>`).
    /// Rendered as `<T: JsGeneric, …>` on the `pub type` decl and
    /// propagated to every `this: &Type<T, …>` reference inside the
    /// extern block.
    type_params: Vec<ts_gen::ir::TypeParam>,
    /// Codegen context for type resolution.
    cgctx: Option<&'a CodegenContext<'a>>,
    /// Scope for type reference resolution. For class-like configs
    /// this is the type's body scope (holds its `<T, …>`).
    scope: ScopeId,
    /// The methods of `members` with a `_typed` twin, as the twin reads
    /// them.
    typed: Vec<Member>,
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
fn generated_names(
    members: &[Member],
    is_abstract: bool,
    dictionary: bool,
) -> &'static [&'static str] {
    if dictionary {
        &["new", "builder", "build"]
    } else if !is_abstract && members.iter().any(|m| matches!(m, Member::Constructor(_))) {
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

    /// The enum a property's setter shares with its getter, read in the
    /// property's own `scope`; see [`super::typemap::setter_enum`].
    fn setter_enum(
        &self,
        js_name: &str,
        ty: &TypeRef,
        scope: ScopeId,
    ) -> Option<super::typemap::SetterEnum> {
        super::typemap::setter_enum(
            ty,
            self.cgctx,
            scope,
            &self.from_module(),
            super::typemap::ReturnAnchor {
                base: js_name,
                kind: super::typemap::ReturnAnchorKind::Getter,
                parent: Some(&self.rust_name),
            },
        )
    }

    /// A setter's single parameter, typed so literal members route through
    /// the getter's enum.
    fn setter_param(
        &self,
        js_name: &str,
        ty: &TypeRef,
        slice_mode: Option<ts_gen::ir::SliceModeHint>,
        scope: ScopeId,
    ) -> ts_gen::ir::Param {
        // A property retains its value, which a view wouldn't outlive.
        let slice_mode = slice_mode.map(|m| match m {
            ts_gen::ir::SliceModeHint::View { .. } => ts_gen::ir::SliceModeHint::Copy,
            m => m,
        });
        let mut type_ref = match self.setter_enum(js_name, ty, scope) {
            Some(e) => e.param_type(),
            None => ty.clone(),
        };
        if let Some(widened) = slice_mode.and_then(|m| m.widen_bare_typed_array(&type_ref)) {
            type_ref = widened;
        }
        ts_gen::ir::Param {
            name: "val".to_string(),
            js_name: None,
            type_ref,
            optional: false,
            variadic: false,
            slice_mode,
        }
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
    let mut found: Vec<(ScopeId, ts_gen::ir::MethodMember)> = scopes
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
        let typed = super::type_params::erase_uninferrable_in_members(&mut members, cgctx);
        ClassConfig {
            rust_name: decl.name.clone(),
            js_name: decl.js_name.clone(),
            extends,
            module,
            js_namespace: Vec::new(),
            is_abstract: decl.is_abstract,
            runtime_class: true,
            member_names: member_names(
                &members,
                generated_names(&members, decl.is_abstract, false),
            ),
            members,
            type_params: decl.type_params.clone(),
            cgctx,
            scope,
            typed,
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
        let typed = super::type_params::erase_uninferrable_in_members(&mut members, cgctx);
        ClassConfig {
            rust_name: decl.name.clone(),
            js_name: decl.js_name.clone(),
            extends,
            module,
            js_namespace: Vec::new(),
            is_abstract: false,
            runtime_class: false,
            member_names: member_names(&members, generated_names(&members, false, dictionary)),
            members,
            type_params: decl.type_params.clone(),
            cgctx,
            scope,
            typed,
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
            is_abstract: self.is_abstract,
            runtime_class: self.runtime_class,
            members,
            member_names: self.member_names.clone(),
            type_params: self.type_params.clone(),
            cgctx: self.cgctx,
            scope: self.scope,
            typed: self.typed.clone(),
        }
    }

    /// Build a `ClassConfig` from a [`DiscriminatedUnionDecl`]. Members
    /// are the merged shape — used for the extern block (one getter /
    /// setter set covering every property across branches). Per-branch
    /// information is passed alongside through
    /// [`generate_dictionary_factory_with_passes`] in the caller.
    pub(crate) fn from_discriminated_union(
        decl: &ts_gen::ir::DiscriminatedUnionDecl,
        ctx: &ModuleContext,
        cgctx: Option<&'a CodegenContext>,
        _enclosing_scope: ScopeId,
    ) -> Self {
        let scope = decl.body_scope;
        let module = match ctx {
            ModuleContext::Module(m) => Some(m.clone()),
            ModuleContext::Global => None,
        };
        let mut members = decl.members.clone();
        let typed = super::type_params::erase_uninferrable_in_members(&mut members, cgctx);
        ClassConfig {
            rust_name: decl.name.clone(),
            js_name: decl.js_name.clone(),
            extends: vec![quote! { Object }],
            module,
            js_namespace: Vec::new(),
            is_abstract: false,
            runtime_class: false,
            member_names: member_names(&members, generated_names(&members, false, true)),
            members,
            type_params: decl.type_params.clone(),
            cgctx,
            scope,
            typed,
        }
    }

    /// The method or static method whose type parameters `scope` holds,
    /// as its `_typed` twin reads it, when it has one.
    fn typed(&self, scope: ScopeId) -> Option<&Member> {
        self.typed.iter().find(|m| match m {
            Member::Method(m) => m.body_scope == scope,
            Member::StaticMethod(m) => m.body_scope == scope,
            _ => false,
        })
    }

    /// The `_typed` twins of `plain`, the bindings of the method group
    /// `spec`.
    fn typed_twins(
        &self,
        spec: &CallableSpec<'_>,
        form: super::ir_callables::Form,
        plain: &[FunctionSignature],
        names: &mut LocalScope,
    ) -> Vec<FunctionSignature> {
        if !spec
            .overloads
            .iter()
            .any(|o| self.typed(o.body_scope).is_some())
        {
            return Vec::new();
        }
        let typed: Vec<Overload> = spec
            .overloads
            .iter()
            .map(|o| match self.typed(o.body_scope) {
                Some(Member::Method(m)) => Overload {
                    params: &m.params,
                    return_type: &m.return_type,
                    ..*o
                },
                Some(Member::StaticMethod(m)) => Overload {
                    params: &m.params,
                    return_type: &m.return_type,
                    ..*o
                },
                _ => *o,
            })
            .collect();
        let module = self.from_module();
        super::type_params::typed_twins(
            &CallableSpec {
                overloads: &typed,
                ..spec.clone()
            },
            ir_site(self, form),
            plain,
            names,
            self.cgctx,
            &|sig, anchor| {
                to_return_type(
                    &sig.return_type,
                    sig.catch,
                    &sig.form,
                    sig.js_string_return,
                    sig.error_type.as_ref(),
                    self.cgctx,
                    sig.body_scope,
                    &module,
                    super::typemap::ReturnAnchor {
                        base: anchor,
                        kind: super::typemap::ReturnAnchorKind::Callable,
                        parent: Some(&self.rust_name),
                    },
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
            for (arg, rows) in &t.impls {
                let Some(arg) = self.ir_enum(arg) else {
                    continue;
                };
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
                let arg = lower(&arg);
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
    fn type_param_default_tokens(&self, tp: &ts_gen::ir::TypeParam) -> TokenStream {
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
        tp: &ts_gen::ir::TypeParam,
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

/// Generate a Rust `impl` block with factory constructors for a dictionary interface.
///
/// Produces `new()` plus expanded variants like `new_with_status(status: f64)`,
/// `new_with_status_and_status_text(status: f64, status_text: &str)`, etc.
/// Each factory creates a bare `Object`, sets the provided properties via their
/// setters, and returns it cast to the dictionary type.
/// Generate a Rust `impl` block with `new()` and `builder()` for a dictionary interface.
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
fn generate_dictionary_factory(config: &ClassConfig) -> TokenStream {
    generate_dictionary_factory_with_passes(config, None)
}

/// Same as [`generate_dictionary_factory`] but lets the caller override
/// the **required-field passes** that drive `new_*` / `builder_*`
/// generation.
///
/// * `None` — single pass over the merged required-getter set. This is
///   the regular-interface and dictionary path.
/// * `Some(passes)` — one pass per entry; each entry's getters drive
///   one cohort of `new_*` / `builder_*` variants. Used for
///   discriminated unions, where each branch contributes a distinct
///   required-field pass and produces its own per-discriminant
///   factories.
///
/// The wrapper struct's fluent setters (the
/// `optional`-fields-on-the-merged-shape side) are unchanged across
/// passes — they always reflect the merged optional set, which is the
/// runtime-permissive view callers can always tweak.
pub(crate) fn generate_dictionary_factory_with_passes(
    config: &ClassConfig,
    factory_required_overrides: Option<Vec<Vec<&ts_gen::ir::GetterMember>>>,
) -> TokenStream {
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

    // If any getter lacks a corresponding setter the type has readonly
    // properties, which means it is not constructible via setters — skip
    // the builder entirely and only emit a bare `new()`.
    let setter_types: std::collections::HashMap<&str, &ts_gen::ir::TypeRef> = config
        .members
        .iter()
        .filter_map(|m| {
            if let Member::Setter(s) = m {
                Some((s.js_name.as_str(), &s.type_ref))
            } else {
                None
            }
        })
        .collect();
    let has_readonly = config.members.iter().any(|m| {
        if let Member::Getter(g) = m {
            !setter_types.contains_key(g.js_name.as_str())
        } else {
            false
        }
    });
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
    if has_readonly {
        let all_optional = config
            .members
            .iter()
            .all(|m| !matches!(m, Member::Getter(g) if !g.optional));
        let default_impl = all_optional.then_some(&default_impl);
        let plain = generic.then(|| {
            let (decl, args) = config.open_instantiation(&[]);
            quote! {
                impl #decl #rust_type_ident #args {
                    #[allow(clippy::new_without_default)]
                    pub fn new() -> Self {
                        Self::#bare_new()
                    }
                }
            }
        });
        return quote! {
            impl #type_decl #rust_type {
                #[allow(clippy::new_without_default)]
                pub fn #bare_new() -> #rust_type {
                    #[allow(unused_unsafe)]
                    unsafe { JsValue::from(js_sys::Object::new()).unchecked_into() }
                }
            }
            #plain
            #default_impl
        };
    }

    // Collect getter properties for builder methods
    let getters: Vec<&ts_gen::ir::GetterMember> = config
        .members
        .iter()
        .filter_map(|m| {
            if let Member::Getter(g) = m {
                Some(g)
            } else {
                None
            }
        })
        .collect();

    // Partition getters by the merged-shape `optional` flag. This
    // partition drives the wrapper's fluent setters (optional set) and
    // is the default required-field pass when no per-branch override is
    // supplied.
    let mut required_getters: Vec<&ts_gen::ir::GetterMember> = Vec::new();
    let mut optional_getters: Vec<&ts_gen::ir::GetterMember> = Vec::new();
    for g in &getters {
        if g.optional {
            optional_getters.push(g);
        } else {
            required_getters.push(g);
        }
    }

    // The list of required-field passes drives `new_*` / `builder_*`
    // generation. Plain interfaces / dictionaries get a single pass
    // (the merged required set). Discriminated unions thread one pass
    // per branch via `factory_required_overrides` so that each
    // branch's required fields surface as positional args in its own
    // `new_<discriminator>(...)` variant — see
    // [`generate_dictionary_factory_with_passes`].
    let required_passes: Vec<Vec<&ts_gen::ir::GetterMember>> =
        factory_required_overrides.unwrap_or_else(|| vec![required_getters.clone()]);

    // When every property is required, the builder type is dead weight: it
    // would carry only `pub fn build(self) -> Foo` with nothing to chain,
    // so we suppress it. `new(reqs)` still gets emitted but inlines the
    // construction directly. See the dictionary-builder convention in
    // `CONVENTIONS.md` for the rule.
    //
    // For discriminated unions the merged-shape optional set is what
    // populates the wrapper's setters, so the decision keys off
    // `optional_getters` regardless of the per-branch `required_passes`.
    let emit_builder = !optional_getters.is_empty();

    // Resolve each getter through the setter pipeline. Multi-overload
    // setters (e.g. `set_from(&str)` + `set_from_with_email_address(&EmailAddress)`
    // for `from: string | EmailAddress`) produce multiple sigs — we
    // cartesian-product across required fields below to expose every
    // combination as its own `new` / `builder` variant.
    // A factory/builder argument takes the property's `{@slice mode}`
    // hint, carried on the corresponding setter member.
    let slice_mode_of = |js_name: &str| {
        config.members.iter().find_map(|m| match m {
            Member::Setter(s) if s.js_name == js_name => s.slice_mode,
            _ => None,
        })
    };
    // Factories call the setter the extern block emits, so they take its
    // type, not the getter's: a discriminated-union branch narrows its getter
    // (`disposition: "inline"`), while the setter keeps the merged type
    // (`"inline" | "attachment"`) and with it the enum a literal is passed as.
    let assigned_type = |g: &ts_gen::ir::GetterMember| -> ts_gen::ir::TypeRef {
        setter_types
            .get(g.js_name.as_str())
            .map_or_else(|| g.type_ref.clone(), |t| (*t).clone())
    };
    let resolve_setter_sigs = |g: &ts_gen::ir::GetterMember| -> Vec<FunctionSignature> {
        let slice_mode = slice_mode_of(&g.js_name);
        let Some(ty) = setter_type(
            config,
            &g.js_name,
            &assigned_type(g),
            slice_mode,
            g.scope,
            super::ir_callables::Form::Set,
        ) else {
            return Vec::new();
        };
        let setter_param = config.setter_param(&g.js_name, &ty, slice_mode, g.scope);
        let mut setter_used = LocalScope::default();
        let void = ts_gen::ir::TypeRef::Void;
        // An inherited member's associated type reads through this type's
        // parameter.
        let body_scope = match config.reads_assoc(&ty) {
            true => config.scope,
            false => g.scope,
        };
        let setter_overloads = [Overload {
            params: &[setter_param],
            return_type: &void,
            body_scope,
            throws: &ts_gen::ir::Throws::None,
            async_modifier: false,
            doc: &None,
        }];
        let setter_name = config.setter_name(MemberKind::Property, &g.js_name);
        let sigs = build_signatures(
            &CallableSpec {
                js_name: &g.js_name,
                rust_name: Some(&setter_name),
                kind: SignatureKind::Setter,
                overloads: &setter_overloads,
                module: &config.from_module(),
            },
            &mut setter_used,
            config.cgctx,
        );
        setter_arms(
            config,
            &g.js_name,
            g.scope,
            super::ir_callables::Form::Set,
            sigs,
        )
    };

    // Per required field, decompose the type ref into a list of
    // *options*. Each option becomes one cell in the cartesian product
    // across fields; literal-typed members are special-cased so the
    // user picks the discriminant via the function name (`new_inline`)
    // rather than passing the literal as a `&str` argument.
    enum FieldOption {
        /// String/number/boolean literal baked into the body. No param
        /// contributed; the suffix part is the literal value.
        Literal {
            /// JS field name (`disposition`) — used for the doc bullet.
            field_js_name: String,
            /// JSDoc on the original getter (if any).
            field_doc: Option<String>,
            /// TS source form of the literal — `"inline"`, `42`, `true` —
            /// rendered into the bullet as
            /// `` `disposition: "inline"` ``.
            literal_display: String,
            suffix: String,
            setter_ident: syn::Ident,
            literal_expr: TokenStream,
        },
        /// Free-form value: contributes a normal positional parameter.
        Value {
            field_doc: Option<String>,
            param: ConcreteParam,
            /// The scope the field's type resolves in.
            scope: ScopeId,
            setter_ident: syn::Ident,
            /// A required field admitting `undefined` takes `Option<T>`, and
            /// `None` leaves the setter, which takes the plain `T`, uncalled.
            unwrap: bool,
            /// Whether the setter takes a value, which its `null` arm doesn't.
            takes_value: bool,
        },
    }
    struct FieldDim {
        options: Vec<FieldOption>,
    }

    // Decompose a getter's `type_ref` into union members + ABI
    // fan-out flavors.
    let split_union = |ty: &ts_gen::ir::TypeRef, scope: ScopeId| -> Vec<ts_gen::ir::TypeRef> {
        crate::signatures::flatten_dictionary_field(ty, config.cgctx, scope)
    };

    // Helper that turns one required-getter list into a list of
    // `FieldDim`s — the cartesian product axes for that pass — or the
    // name of a field without a setter, which no factory can set.
    let build_field_dims = |required: &[&ts_gen::ir::GetterMember]| -> Result<_, String> {
        let mut field_dims: Vec<FieldDim> = Vec::new();
        for g in required {
            let param_name = config.member_base(MemberKind::Property, &g.js_name);
            let setters = resolve_setter_sigs(g);
            if setters.is_empty() {
                return Err(g.js_name.clone());
            }

            // Each alternative (union member or ABI fan-out flavor)
            // maps to one option. Literals find their setter by
            // matching the setter's param type_ref structurally;
            // non-literals get their own option with an
            // `expand_signatures`-compatible param. Fan-out flavors
            // emitted by `flatten_type` (e.g. `JsString` next to
            // `String`) appear as additional Value alternatives and
            // pick up their matching setter (`set_from_with_js_string`)
            // via the same `pick_setter` lookup.
            let mut options: Vec<FieldOption> = Vec::new();
            // An associated type is passed whole, as its setter takes it.
            let members = match setters.first().and_then(|s| s.params.first()) {
                Some(p) if setters.len() == 1 && config.reads_assoc(&p.type_ref) => {
                    vec![p.type_ref.clone()]
                }
                _ => split_union(&g.type_ref, g.scope),
            };
            // A lone setter taking an enum the IR names (`WorkflowInstanceStatus`)
            // is passed its variant; otherwise the getter's enum routes the
            // parse's literals.
            let named_enum = match (&setters[..], config.cgctx) {
                ([sig], Some(cgctx)) => sig.params.first().and_then(|p| {
                    let path = p.type_ref.without_undefined();
                    let ts_gen::ir::TypeRef::Reference { segments, .. } = &path else {
                        return None;
                    };
                    let id = cgctx.gctx.resolve_path(g.scope, &segments.join("."))?;
                    let TypeKind::StringEnum(e) = &cgctx.gctx.get_type(id).kind else {
                        return None;
                    };
                    let variants = e
                        .variants
                        .iter()
                        .map(|v| {
                            let literal = ts_gen::ir::TypeRef::StringLiteral(v.js_value.clone());
                            (literal, v.rust_name.clone())
                        })
                        .collect::<Vec<_>>();
                    Some((path, variants))
                }),
                _ => None,
            };
            let setter_enum = named_enum
                .is_none()
                .then(|| config.setter_enum(&g.js_name, &assigned_type(g), g.scope))
                .flatten();
            let any_literal = members.iter().any(|m| {
                matches!(
                    m,
                    ts_gen::ir::TypeRef::StringLiteral(_)
                        | ts_gen::ir::TypeRef::NumberLiteral(_)
                        | ts_gen::ir::TypeRef::BooleanLiteral(_)
                )
            });
            let value_members: Vec<&ts_gen::ir::TypeRef> = members
                .iter()
                .filter(|m| {
                    !matches!(
                        m,
                        ts_gen::ir::TypeRef::StringLiteral(_)
                            | ts_gen::ir::TypeRef::NumberLiteral(_)
                            | ts_gen::ir::TypeRef::BooleanLiteral(_)
                    )
                })
                .collect();

            // Setter expansion dedups by rendered Rust type, keeping only the
            // first member of each (`"x" | "y"` leaves one setter typed
            // `"x"`), so match on the rendered type rather than the IR.
            fn param_type(sig: &FunctionSignature) -> Option<&ts_gen::ir::TypeRef> {
                sig.params.first().map(|p| &p.type_ref)
            }
            let find_setter = |target: &ts_gen::ir::TypeRef| -> Option<&FunctionSignature> {
                let render = |param: &ConcreteParam| {
                    super::signatures::render_param_type(
                        param,
                        config.cgctx,
                        g.scope,
                        &ts_gen::ir::ModuleContext::Global,
                    )
                    .to_string()
                };
                let target_rendered = render(&ConcreteParam {
                    name: String::new(),
                    type_ref: target.clone(),
                    variadic: false,
                    slice_mode: None,
                    omittable_first: false,
                });
                setters
                    .iter()
                    .find(|sig| {
                        sig.params
                            .first()
                            .is_some_and(|p| render(p) == target_rendered)
                    })
                    .or_else(|| setters.iter().find(|sig| param_type(sig) == Some(target)))
            };
            let pick_setter = |target: &ts_gen::ir::TypeRef| -> Option<syn::Ident> {
                find_setter(target).map(|sig| super::typemap::make_ident(&sig.rust_name))
            };
            // Fallback for fields without per-member setter granularity:
            // the first setter handles everything (typical when the IR
            // only synthesised one setter for the whole union).
            let default_setter = super::typemap::make_ident(&setters[0].rust_name);

            // A literal the setter routes through its enum is passed as
            // that enum's variant.
            let enum_literal = |m: &ts_gen::ir::TypeRef| {
                if let Some((path, variants)) = &named_enum {
                    let (_, v) = variants.iter().find(|(l, _)| l == m)?;
                    let variant = super::typemap::make_ident(v);
                    let ty = super::typemap::to_syn_type(
                        path,
                        TypePosition::RETURN,
                        config.cgctx,
                        g.scope,
                        &config.from_module(),
                    );
                    return Some((default_setter.clone(), quote! { #ty::#variant }));
                }
                let e = setter_enum.as_ref()?;
                let variant = super::typemap::make_ident(e.variant(m)?);
                let enum_ident = super::typemap::make_ident(&e.name);
                let setter_ident = pick_setter(&ts_gen::ir::TypeRef::ident(e.name.clone()))?;
                Some((setter_ident, quote! { #enum_ident::#variant }))
            };
            for m in &members {
                match m {
                    ts_gen::ir::TypeRef::StringLiteral(s) => {
                        let (setter_ident, literal_expr) = enum_literal(m).unwrap_or_else(|| {
                            let setter = pick_setter(m).unwrap_or_else(|| default_setter.clone());
                            (setter, quote! { #s })
                        });
                        options.push(FieldOption::Literal {
                            field_js_name: g.js_name.clone(),
                            field_doc: g.doc.clone(),
                            literal_display: format!("\"{s}\""),
                            suffix: format!("_{}", to_snake_case(s)),
                            setter_ident,
                            literal_expr,
                        });
                    }
                    ts_gen::ir::TypeRef::NumberLiteral(n) => {
                        let (setter_ident, literal_expr) = enum_literal(m).unwrap_or_else(|| {
                            let setter = pick_setter(m).unwrap_or_else(|| default_setter.clone());
                            let lit = proc_macro2::Literal::f64_unsuffixed(n.abs());
                            let sign = n.is_sign_negative().then(|| quote! { - });
                            (setter, quote! { #sign #lit })
                        });
                        options.push(FieldOption::Literal {
                            field_js_name: g.js_name.clone(),
                            field_doc: g.doc.clone(),
                            literal_display: n.to_string(),
                            suffix: format!("_{}", ts_gen::util::naming::number_literal_snake(*n)),
                            setter_ident,
                            literal_expr,
                        });
                    }
                    ts_gen::ir::TypeRef::BooleanLiteral(b) => {
                        let setter_ident = pick_setter(m).unwrap_or_else(|| default_setter.clone());
                        options.push(FieldOption::Literal {
                            field_js_name: g.js_name.clone(),
                            field_doc: g.doc.clone(),
                            literal_display: b.to_string(),
                            suffix: format!("_{}", b),
                            setter_ident,
                            literal_expr: quote! { #b },
                        });
                    }
                    _ => {}
                }
            }
            // Non-literal members: if the union mixed literals with
            // concrete types, those concrete types still need their own
            // value options (e.g. `disposition: "inline" | string` →
            // `new_inline()` plus a catch-all `new(disposition: &str)`).
            // For purely non-literal unions we emit one value option
            // per member.
            let value_targets: Vec<&ts_gen::ir::TypeRef> = if any_literal {
                value_members
            } else {
                members.iter().collect()
            };
            // A lone setter takes the field whole, at the type it reads,
            // which the parse's may render apart from: the IR can read
            // `WorkflowDelayDuration | number` as the one alias holding both.
            let lone = (setters.len() == 1).then(|| &setters[0]);
            let mut assigned_types: Vec<ts_gen::ir::TypeRef> = Vec::new();
            for m in value_targets {
                let unwrap = m.admits_undefined();
                let target = m.without_undefined();
                let setter = find_setter(&target).or(lone);
                let setter_ident = setter
                    .map(|sig| super::typemap::make_ident(&sig.rust_name))
                    .unwrap_or_else(|| default_setter.clone());
                let assigned = setter.and_then(param_type).unwrap_or(&target).clone();
                if assigned_types.contains(&assigned) {
                    continue;
                }
                assigned_types.push(assigned.clone());
                let takes_value = assigned != ts_gen::ir::TypeRef::Null;
                let type_ref = if unwrap {
                    assigned.with_empties(ts_gen::ir::Nullability::Undefined)
                } else {
                    assigned
                };
                let param = ConcreteParam {
                    name: param_name.clone(),
                    type_ref,
                    variadic: false,
                    slice_mode: None,
                    omittable_first: false,
                };
                options.push(FieldOption::Value {
                    field_doc: g.doc.clone(),
                    param,
                    scope: g.scope,
                    setter_ident,
                    unwrap,
                    takes_value,
                });
            }
            if options.is_empty() {
                continue;
            }
            field_dims.push(FieldDim { options });
        }
        Ok(field_dims)
    };

    // For each combo: collect the value params (literals contribute
    // only to the suffix, not to the param list) plus the markdown
    // bullets that document this variant. Literal bullets render the
    // baked-in value; value bullets read off the original getter's
    // JSDoc.
    struct ComboPlan {
        literal_suffix: String,
        value_params: Vec<ConcreteParam>,
        value_scopes: Vec<ScopeId>,
        init_calls: Vec<TokenStream>,
        arg_idents: Vec<syn::Ident>,
        /// Lines like `` `disposition: "inline"`: <getter doc> `` that
        /// describe the literal discriminants baked into this variant.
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

    // A literal names its variant when its field offers a choice: several
    // options within a pass, or different literals across passes (each
    // branch of a discriminated union pins one).
    let mut literals_across_passes: HashMap<String, HashSet<String>> = HashMap::new();
    if required_passes.len() > 1 {
        for pass in &required_passes {
            for dim in build_field_dims(pass).into_iter().flatten() {
                for opt in dim.options {
                    if let FieldOption::Literal {
                        field_js_name,
                        suffix,
                        ..
                    } = opt
                    {
                        literals_across_passes
                            .entry(field_js_name)
                            .or_default()
                            .insert(suffix);
                    }
                }
            }
        }
    }

    let mut builder_variants: Vec<TokenStream> = Vec::new();
    let mut new_variants: Vec<TokenStream> = Vec::new();
    // The plain factories of each open instantiation, by the type
    // parameters its arguments mention.
    let mut open_variants: Vec<(Vec<String>, Vec<TokenStream>)> = Vec::new();
    // Shared across passes so a discriminator combo emitted by branch A
    // doesn't get re-emitted under the same name by branch B.
    let mut emitted_names: HashSet<String> = HashSet::new();
    // Required fields whose literal names a factory. Without optional
    // fields, the factories still get a builder, which can set these.
    let mut literal_choice_fields: HashSet<String> = HashSet::new();
    let mut skipped_passes = 0;

    for required_pass in &required_passes {
        // A pass that covers every merged-optional field doesn't need
        // a `builder_<suffix>` companion — going through it would
        // immediately call `.build()` since there are no fluent
        // setters left to chain. Inline the construction into `new_*`
        // and skip the builder variant for that pass.
        //
        // For plain interfaces (single pass over the merged required
        // set) this collapses to the existing `!emit_builder` rule:
        // when no merged optional exists at all, `pass_covers_optionals`
        // is trivially true and we fall through the inlined-body path.
        let pass_covers_optionals = optional_getters
            .iter()
            .all(|opt| required_pass.iter().any(|req| req.js_name == opt.js_name));

        let mut field_dims = match build_field_dims(required_pass) {
            Ok(dims) => dims,
            Err(field) => {
                if let Some(c) = config.cgctx {
                    let at = match ir_site(config, super::ir_callables::Form::Set) {
                        Some(site) => {
                            let module = site.module.map(|m| format!("{m}:")).unwrap_or_default();
                            format!("{module}{}", site.path.join("."))
                        }
                        None => config.js_name.clone(),
                    };
                    c.warn(format!(
                        "`{at}.{field}`: a required field without a setter; `new` and \
                         `builder` skipped"
                    ));
                }
                skipped_passes += 1;
                continue;
            }
        };
        // Each field's option count before the combo cap below truncates
        // it: whether a literal names the variant depends on the field
        // offering a choice, not on how many options survive the cap.
        let dim_option_counts: Vec<usize> = field_dims.iter().map(|d| d.options.len()).collect();

        // Cap the dict-factory cartesian. The product across
        // required fields can blow up (a 13-required-field dict
        // with a few small unions each is the case that motivated
        // this cap — workers-types' `AIGatewayHeaders`).
        // Above the cap, every field's options collapse to its
        // single idiomatic-LUB Value option so the cartesian
        // degenerates to one combo per literal-prefix group.
        const DICT_FACTORY_COMBO_LIMIT: usize = 64;
        let combo_count: usize = dim_option_counts
            .iter()
            .fold(1usize, |a, &n| a.saturating_mul(n));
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
                dim.options.truncate(1);
            }
        }

        // Cartesian product across field dimensions → list of combos
        // (each is a Vec<&FieldOption>).
        let combos: Vec<Vec<&FieldOption>> = if field_dims.is_empty() {
            vec![vec![]]
        } else {
            let mut acc: Vec<Vec<&FieldOption>> = vec![vec![]];
            for dim in &field_dims {
                acc = acc
                    .into_iter()
                    .flat_map(|prefix| {
                        dim.options.iter().map(move |opt| {
                            let mut next = prefix.clone();
                            next.push(opt);
                            next
                        })
                    })
                    .collect();
            }
            acc
        };

        let mut plans: Vec<ComboPlan> = Vec::with_capacity(combos.len());
        for combo in &combos {
            let mut literal_suffix = String::new();
            let mut value_params: Vec<ConcreteParam> = Vec::new();
            let mut value_scopes: Vec<ScopeId> = Vec::new();
            let mut init_calls: Vec<TokenStream> = Vec::new();
            let mut arg_idents: Vec<syn::Ident> = Vec::new();
            let mut literal_doc_bullets: Vec<String> = Vec::new();
            let mut provided_doc_bullets: Vec<String> = Vec::new();
            let mut inlined: Vec<String> = Vec::new();
            let mut inlined_documented = false;
            for (dim_index, opt) in combo.iter().enumerate() {
                match opt {
                    FieldOption::Literal {
                        field_js_name,
                        field_doc,
                        literal_display,
                        suffix,
                        setter_ident,
                        literal_expr,
                    } => {
                        // A field with a single literal option offers no
                        // choice, so it is baked in without naming the
                        // variant after it (`new`, not `new_0_none__`).
                        if dim_option_counts[dim_index] > 1
                            || literals_across_passes
                                .get(field_js_name)
                                .is_some_and(|values| values.len() > 1)
                        {
                            literal_suffix.push_str(suffix);
                            literal_choice_fields.insert(field_js_name.clone());
                        }
                        init_calls.push(quote! { inner.#setter_ident(#literal_expr); });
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
                    } if matches!(param.type_ref, ts_gen::ir::TypeRef::Null) => {
                        init_calls.push(quote! { inner.#setter_ident(); });
                        value_params.push(param.clone());
                        value_scopes.push(*scope);
                    }
                    FieldOption::Value {
                        field_doc,
                        param,
                        scope,
                        setter_ident,
                        unwrap,
                        takes_value,
                    } => {
                        let arg_ident =
                            super::signatures::dictionary_param_ident(&param.name, config.cgctx);
                        arg_idents.push(arg_ident.clone());
                        init_calls.push(match (unwrap, takes_value) {
                            (true, true) => quote! {
                                if let Some(val) = #arg_ident {
                                    inner.#setter_ident(val);
                                }
                            },
                            (true, false) => quote! {
                                if #arg_ident.is_some() {
                                    inner.#setter_ident();
                                }
                            },
                            _ => quote! { inner.#setter_ident(#arg_ident); },
                        });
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
                literal_suffix,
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

        // Without optional fields, a pass whose literals name its factories
        // still gets a builder, whose methods set those fields.
        let pass_emit_builder = if emit_builder {
            !pass_covers_optionals
        } else {
            plans.iter().any(|p| !p.literal_suffix.is_empty())
        };

        // Compute `_with_X[_and_Y]` suffixes ONLY across combos sharing
        // the same literal prefix within this pass. Combos with
        // distinct literal prefixes are already disambiguated by the
        // prefix; combos in different passes can collide on prefix but
        // are deduped via `emitted_names` below.
        let mut value_suffixes: Vec<String> = vec![String::new(); plans.len()];
        let mut by_prefix: HashMap<String, Vec<usize>> = HashMap::new();
        for (i, p) in plans.iter().enumerate() {
            by_prefix
                .entry(p.literal_suffix.clone())
                .or_default()
                .push(i);
        }
        for indices in by_prefix.values() {
            let group_params: Vec<Vec<ConcreteParam>> = indices
                .iter()
                .map(|&i| plans[i].value_params.clone())
                .collect();
            let group_suffixes = crate::signatures::compute_suffixes_pub(&group_params);
            for (suffix, &i) in group_suffixes.iter().zip(indices) {
                value_suffixes[i] = suffix.clone();
            }
        }

        for (plan, value_suffix) in plans.iter().zip(&value_suffixes) {
            let full_suffix = format!("{}{}", plan.literal_suffix, value_suffix);
            // Dedup combos that produce the same final name (e.g. when
            // a discriminator collapse plus a value collapse converge,
            // or when two passes happen to compute the same combo).
            if !emitted_names.insert(full_suffix.clone()) {
                continue;
            }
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

            if pass_emit_builder {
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
                // No useful builder for this pass: either the type has
                // no optional fields at all (plain dictionary,
                // `!emit_builder`) or this branch's required set
                // already covers every merged-optional field
                // (`pass_covers_optionals`). Inline the construction
                // into `new_*` and skip the redundant `builder_*`.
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
    let kept_builder = !emit_builder && !builder_variants.is_empty();
    let builder_fields: Vec<&ts_gen::ir::GetterMember> = if kept_builder {
        getters
            .iter()
            .copied()
            .filter(|g| literal_choice_fields.contains(&g.js_name))
            .collect()
    } else {
        optional_getters.clone()
    };
    for g in &builder_fields {
        let base = config.member_base(MemberKind::Property, &g.js_name);
        let setter_name = config.setter_name(MemberKind::Property, &g.js_name);
        for sig in resolve_setter_sigs(g) {
            // The builder has no methods of its own to avoid, so it follows
            // the getter's name, with the setter's expansion suffix.
            let suffix = sig.rust_name.strip_prefix(&setter_name).unwrap_or_default();
            let builder_method_name = if suffix.is_empty() {
                public_rust_name(&base)
            } else {
                let stem = config.member_stem(MemberKind::Property, &g.js_name);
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

    // No factory can build it, so it has no builder either.
    if skipped_passes == required_passes.len() {
        return quote! {};
    }
    let default_impl = required_passes
        .iter()
        .all(Vec::is_empty)
        .then_some(default_impl);
    let open_impls = open_variants.iter().map(|(mentioned, variants)| {
        let (decl, args) = config.open_instantiation(mentioned);
        quote! {
            impl #decl #rust_type_ident #args {
                #(#variants)*
            }
        }
    });
    if emit_builder || kept_builder {
        quote! {
            impl #type_decl #rust_type {
                #(#new_variants)*
                #(#builder_variants)*
            }
            #(#open_impls)*
            #default_impl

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
    use ts_gen::ir::{ConstructorMember, MethodMember, StaticMethodMember};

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
            Member::Constructor(ctor) if !config.is_abstract => {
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
            Member::Constructor(_) if !config.is_abstract => {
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
                let overloads: Vec<Overload> = constructor_overloads
                    .iter()
                    .map(|c| Overload {
                        params: &c.params,
                        return_type: &return_type,
                        body_scope: c.scope,
                        throws: &c.throws,
                        async_modifier: false,
                        doc: &c.doc,
                    })
                    .collect();
                let sigs = super::ir_callables::build(
                    &CallableSpec {
                        js_name: &config.js_name,
                        rust_name: None,
                        kind: SignatureKind::Constructor,
                        overloads: &overloads,
                        module: &module,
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
                let overloads: Vec<Overload> = group
                    .iter()
                    .map(|m| Overload {
                        params: &m.params,
                        return_type: &m.return_type,
                        body_scope: m.body_scope,
                        throws: &m.throws,
                        async_modifier: m.async_modifier,
                        doc: &m.doc,
                    })
                    .collect();
                let base = config.member_base(MemberKind::Method, &m.js_name);
                unreserve_base(&mut names, &base);
                let spec = CallableSpec {
                    js_name: &m.js_name,
                    rust_name: Some(&base),
                    kind: SignatureKind::Method,
                    overloads: &overloads,
                    module: &module,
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
                let overloads: Vec<Overload> = group
                    .iter()
                    .map(|m| Overload {
                        params: &m.params,
                        return_type: &m.return_type,
                        body_scope: m.body_scope,
                        throws: &m.throws,
                        async_modifier: m.async_modifier,
                        doc: &m.doc,
                    })
                    .collect();
                let base = config.member_base(MemberKind::StaticMethod, &m.js_name);
                unreserve_base(&mut names, &base);
                let spec = CallableSpec {
                    js_name: &m.js_name,
                    rust_name: Some(&base),
                    kind: SignatureKind::StaticMethod,
                    overloads: &overloads,
                    module: &module,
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
            Member::IndexSignature(_) | Member::Constructor(_) => {
                // IndexSignature: not yet supported in codegen
                // Constructor on abstract class: skip
            }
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
        Some(ts_gen::parse::scope::Binding::TypeParam)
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
    if !open || sig.literal.is_some() {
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
    let name = names.declare(&format!("{}_typed", sig.rust_name), Suffix::Snake);
    let typed = constructor_binding(config, sig, &name, &typed_return, bounds);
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
        super::typemap::ReturnAnchor {
            base: &sig.rust_name,
            kind: super::typemap::ReturnAnchorKind::Callable,
            parent: Some(&config.rust_name),
        },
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
        super::typemap::ReturnAnchor {
            base: &sig.rust_name,
            kind: super::typemap::ReturnAnchorKind::Callable,
            parent: Some(&config.rust_name),
        },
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
        super::typemap::ReturnAnchor {
            base: &sig.rust_name,
            kind: super::typemap::ReturnAnchorKind::Callable,
            parent: Some(&config.rust_name),
        },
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

    let lowered_ty = read_type(&getter.type_ref, getter.optional);
    let form = super::ir_callables::Form::Get;
    let site = ir_site(config, form);
    let lowered_ty = match config
        .inherited_assoc(&getter.js_name, form, getter.scope, false)
        .or_else(|| {
            super::ir_callables::accessor(
                config.cgctx,
                site,
                &getter.js_name,
                &lowered_ty,
                getter.scope,
            )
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
    let anchor = super::typemap::ReturnAnchor {
        base: &getter.js_name,
        kind: super::typemap::ReturnAnchorKind::Getter,
        parent: Some(&config.rust_name),
    };
    let getter_type = super::typemap::to_getter_return_type(
        &lowered_ty,
        config.cgctx,
        getter.scope,
        &config.from_module(),
        anchor,
    );

    let mut wb_parts: Vec<TokenStream> = vec![quote! { method }, quote! { getter }];
    if super::typemap::needs_js_name(&rust_ident, &getter.js_name) {
        let js_name = &getter.js_name;
        wb_parts.push(quote! { js_name = #js_name });
    }
    let error_ty = getter_error_type(
        config,
        (&getter.js_name, &getter.throws, getter.scope),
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
    bounds.extend(config.local_generic_bounds(getter.scope, &[&getter.type_ref]));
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
/// What a getter throws, from the IR where it declares the getter.
fn getter_error_type(
    config: &ClassConfig,
    (js_name, throws, scope): (&str, &ts_gen::ir::Throws, ScopeId),
    form: super::ir_callables::Form,
) -> Option<TokenStream> {
    let ir = config
        .cgctx
        .zip(ir_site(config, form))
        .and_then(|(c, site)| c.ir.as_ref()?.getter_throws(c.gctx, &site, js_name, scope));
    ir.as_ref().unwrap_or(throws).as_type().map(|ty| {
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

/// What a setter writes, from the IR unless the parse widens it to an
/// enum or a slice.
fn setter_type(
    config: &ClassConfig,
    js_name: &str,
    ty: &TypeRef,
    slice_mode: Option<ts_gen::ir::SliceModeHint>,
    scope: ScopeId,
    form: super::ir_callables::Form,
) -> Option<TypeRef> {
    let site = ir_site(config, form);
    // A parent's, at this type's instantiation of it, which the parent's
    // setter takes.
    if let Some(t) = config.inherited_assoc(js_name, form, scope, false) {
        return Some(t);
    }
    let ir = super::ir_callables::accessor(config.cgctx, site, js_name, ty, scope);
    if ir.is_none() {
        if let Some(t) = config.inherited_assoc(js_name, form, scope, true) {
            return Some(t);
        }
        if super::ir_callables::unread(config.cgctx, site, js_name, scope) {
            return None;
        }
    }
    // An associated type, or its row, which the parse reads through a
    // projection.
    if let Some(t) = ir.as_ref().filter(|t| {
        *t != ty && (config.reads_assoc(t) || config.setter_enum(js_name, t, scope).is_some())
    }) {
        return Some(t.clone());
    }
    // The parse's literals route through the getter's enum, unless the IR
    // names the enum they are.
    let named = ir
        .as_ref()
        .is_some_and(|t| matches!(t.without_undefined(), TypeRef::Reference { .. }));
    if slice_mode.is_some() || !named && config.setter_enum(js_name, ty, scope).is_some() {
        return Some(ty.clone());
    }
    Some(ir.unwrap_or_else(|| ty.clone()))
}

/// `sigs` without the `null` arm of the parse's type, unless the IR's
/// setters write `null`: by default it leaves an optional property's to
/// not setting it, an alias's `null` included.
fn setter_arms(
    config: &ClassConfig,
    js_name: &str,
    scope: ScopeId,
    form: super::ir_callables::Form,
    mut sigs: Vec<FunctionSignature>,
) -> Vec<FunctionSignature> {
    let null = |t: &TypeRef| {
        *t == TypeRef::Null || t.split_empties().is_some_and(|(_, n)| n.admits_null())
    };
    let arms = config
        .cgctx
        .zip(ir_site(config, form))
        .and_then(|(c, site)| {
            let (arms, _) = c.ir.as_ref()?.accessors(c.gctx, &site, js_name, scope)?;
            Some(arms)
        });
    if arms.is_some_and(|arms| !arms.iter().any(null)) {
        sigs.retain(|s| !s.params.iter().any(|p| p.type_ref == TypeRef::Null));
    }
    sigs
}

/// Generate instance setter bindings, expanding union types into separate overloads.
fn generate_setter(
    config: &ClassConfig,
    setter: &SetterMember,
    names: &mut LocalScope,
) -> Vec<TokenStream> {
    let this_type = super::typemap::make_ident(&config.effective_rust_name());
    let doc = setter.doc.clone();

    // Treat the setter as a single-param method and expand through signatures
    let Some(ty) = setter_type(
        config,
        setter.js_name.as_str(),
        &setter.type_ref,
        setter.slice_mode,
        setter.scope,
        super::ir_callables::Form::Set,
    ) else {
        return Vec::new();
    };
    if let (Some(ts_gen::ir::SliceModeHint::View { .. }), Some(c)) =
        (setter.slice_mode, config.cgctx)
    {
        c.warn(format!(
            "`{}.{}`: `{{@slice view}}` on a property reads as a copy, as the property retains its value",
            config.js_name, setter.js_name
        ));
    }
    let param = config.setter_param(&setter.js_name, &ty, setter.slice_mode, setter.scope);

    let void = ts_gen::ir::TypeRef::Void;
    let overloads = [Overload {
        params: &[param],
        return_type: &void,
        body_scope: setter.scope,
        throws: &ts_gen::ir::Throws::None,
        async_modifier: false,
        doc: &doc,
    }];
    let setter_name = config.setter_name(MemberKind::Property, &setter.js_name);
    let sigs = build_signatures(
        &CallableSpec {
            js_name: &setter.js_name,
            rust_name: Some(&setter_name),
            kind: SignatureKind::Setter,
            overloads: &overloads,
            module: &config.from_module(),
        },
        names,
        config.cgctx,
    );
    let form = super::ir_callables::Form::Set;
    let sigs = setter_arms(config, &setter.js_name, setter.scope, form, sigs);

    let this_generics = config.type_generics_args();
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
            if super::typemap::needs_js_name(&rust_ident, &format!("set_{}", setter.js_name)) {
                let js_name = &setter.js_name;
                wb_parts.push(quote! { js_name = #js_name });
            }

            let doc = super::doc_tokens(&sig.doc);
            quote! {
                #doc
                #[wasm_bindgen(#(#wb_parts),*)]
                pub fn #rust_ident #fn_generics (this: &#this_type #this_generics, #extern_params);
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

    let lowered_ty = read_type(&getter.type_ref, getter.optional);
    let form = super::ir_callables::Form::StaticGet;
    let site = ir_site(config, form);
    let lowered_ty = match config
        .inherited_assoc(&getter.js_name, form, getter.scope, false)
        .or_else(|| {
            super::ir_callables::accessor(
                config.cgctx,
                site,
                &getter.js_name,
                &lowered_ty,
                getter.scope,
            )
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
        super::typemap::ReturnAnchor {
            base: &getter.js_name,
            kind: super::typemap::ReturnAnchorKind::Getter,
            parent: Some(&config.rust_name),
        },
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
        (&getter.js_name, &getter.throws, getter.scope),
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
    bounds.extend(config.local_generic_bounds(getter.scope, &[&getter.type_ref]));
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

/// Generate static setter bindings, expanding union types into separate overloads.
fn generate_static_setter(
    config: &ClassConfig,
    setter: &StaticSetterMember,
    names: &mut LocalScope,
) -> Vec<TokenStream> {
    let class_ident = super::typemap::make_ident(&config.effective_rust_name());
    let doc = setter.doc.clone();

    let Some(ty) = setter_type(
        config,
        setter.js_name.as_str(),
        &setter.type_ref,
        None,
        setter.scope,
        super::ir_callables::Form::StaticSet,
    ) else {
        return Vec::new();
    };
    let param = config.setter_param(&setter.js_name, &ty, None, setter.scope);

    let void = ts_gen::ir::TypeRef::Void;
    let overloads = [Overload {
        params: &[param],
        return_type: &void,
        body_scope: setter.scope,
        throws: &ts_gen::ir::Throws::None,
        async_modifier: false,
        doc: &doc,
    }];
    let setter_name = config.setter_name(MemberKind::StaticProperty, &setter.js_name);
    let sigs = build_signatures(
        &CallableSpec {
            js_name: &setter.js_name,
            rust_name: Some(&setter_name),
            kind: SignatureKind::StaticSetter,
            overloads: &overloads,
            module: &config.from_module(),
        },
        names,
        config.cgctx,
    );
    let form = super::ir_callables::Form::StaticSet;
    let sigs = setter_arms(config, &setter.js_name, setter.scope, form, sigs);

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

/// A property's type as read: an optional property may be absent, so its
/// read admits `undefined` whatever its type says.
fn read_type(ty: &TypeRef, optional: bool) -> TypeRef {
    if optional {
        ty.clone().with_empties(ts_gen::ir::Nullability::Undefined)
    } else {
        ty.clone()
    }
}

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
    ts_gen::parse::classify::classify_interface(&members)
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
    extends: &[ts_gen::ir::Heritage],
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
            members.retain(|m| {
                matches!(
                    m,
                    Member::Getter(_)
                        | Member::Setter(_)
                        | Member::Method(_)
                        | Member::IndexSignature(_)
                )
            });
            extend_missing(&mut out.beyond_first, members);
        }
    }
    out
}

/// Append the members of `later` whose key no earlier sibling parent
/// already provides: siblings in `extends` order, first wins.
fn extend_missing(members: &mut Vec<Member>, later: Vec<Member>) {
    let present: HashSet<_> = members.iter().map(ts_gen::parse::member_key).collect();
    members.extend(
        later
            .into_iter()
            .filter(|m| !present.contains(&ts_gen::parse::member_key(m))),
    );
}

/// `inherited` followed by `own`, dropping inherited members that `own`
/// redeclares. Overloads share a key, so `own` is appended whole rather
/// than merged entry by entry.
fn inherit_into(inherited: Vec<Member>, own: &[Member]) -> Vec<Member> {
    let own_keys: HashSet<_> = own.iter().map(ts_gen::parse::member_key).collect();
    let mut members: Vec<Member> = inherited
        .into_iter()
        .filter(|m| !own_keys.contains(&ts_gen::parse::member_key(m)))
        .collect();
    members.extend(own.iter().cloned());
    members
}

fn collect_parent_members(
    parent: &TypeRef,
    c: &CodegenContext<'_>,
    scope: ScopeId,
    out: &mut Vec<Member>,
    visited: &mut HashSet<ts_gen::context::TypeId>,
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
        Member::Getter(g) => Member::Getter(ts_gen::ir::GetterMember {
            type_ref: project(&g.type_ref),
            ..g.clone()
        }),
        Member::Setter(st) => Member::Setter(ts_gen::ir::SetterMember {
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
    parents: &[ts_gen::ir::Heritage],
    cgctx: Option<&CodegenContext<'_>>,
    from_module: &ModuleContext,
) -> Vec<TokenStream> {
    let mut out: Vec<TokenStream> = Vec::new();
    for ts_gen::ir::Heritage {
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
