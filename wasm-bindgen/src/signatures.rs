//! The per-callable layer over a callable's bindings: their names, and the
//! `catch` / `try_` / `async fn` / `_promise` forms each takes.
//!
//! The bindings themselves are the callable's IR overloads, one per arm of
//! each `union` parameter (see [`crate::ir_callables`]). Here they are named
//! apart by the `_with_X` / `_with_X_and_Y` vocabulary, where a binding
//! differs from its siblings by a parameter's name (an overload adding
//! `b`) or by its type (a `union` parameter's arm), and each is given the
//! forms its kind, result and `@throws` call for.

use proc_macro2::TokenStream;
use quote::quote;

use crate::typemap::{self, CodegenContext, TypePosition};
use crate::PromiseReturns;
use ts_gen_model::ir::{ModuleContext, Param, Throws, TypeRef};
use ts_gen_model::scope::ScopeId;
use ts_gen_model::util::naming::{ident_chars, snake_ident, to_snake_case, LocalScope, Suffix};

/// What kind of callable an emitter is producing — drives default-naming
/// (`new`, `set_x`, snake-case, …) and which `wasm_bindgen` attributes to
/// stamp on the binding. Setters and constructors don't generate `try_`
/// companions or `async fn` forms.
///
/// This enum is the contract between [`base_rust_name`] and the
/// per-callable emitters in `classes.rs` / `functions.rs`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SignatureKind {
    Constructor,
    Method,
    StaticMethod,
    Function,
    Setter,
    StaticSetter,
}

impl SignatureKind {
    /// Whether this kind can produce a `try_<name>` fallible companion.
    pub fn allows_try_variant(self) -> bool {
        !matches!(self, Self::Constructor | Self::Setter | Self::StaticSetter)
    }

    /// Whether this kind binds a `Promise<T>` return by
    /// [`PromiseReturns`], rather than as a value.
    pub fn binds_promise(self) -> bool {
        !matches!(self, Self::Constructor | Self::Setter | Self::StaticSetter)
    }

    /// Whether the binding catches by default, without `--fallible`
    /// (constructors do; `@throws {never}` still opts out).
    pub fn always_catches(self) -> bool {
        matches!(self, Self::Constructor)
    }
}

/// Compute the default Rust name for a callable's primary variant before
/// any `_with_X` suffix is appended.
///
/// Symbol-keyed methods (`js_name = "[Symbol.iterator]"`) drop the
/// `[Symbol.` prefix and trailing `]` so the Rust name reads
/// naturally — `[Symbol.iterator]` becomes `iterator`, not
/// `symboliterator`. The symbol nature is conveyed by `js_name`; the
/// Rust name doesn't need to repeat it.
pub fn base_rust_name(js_name: &str, kind: SignatureKind) -> String {
    let raw = js_name
        .strip_prefix("[Symbol.")
        .and_then(|rest| rest.strip_suffix(']'))
        .unwrap_or(js_name);
    match kind {
        SignatureKind::Constructor => "new".to_string(),
        SignatureKind::Setter | SignatureKind::StaticSetter => {
            format!("set_{}", snake_ident(raw))
        }
        _ => snake_ident(raw),
    }
}

/// Convert a generated public function/method name into the Rust API spelling.
///
/// Raw identifiers are valid Rust, but public wasm-bindgen bindings follow the
/// web-sys convention of suffixing keywords instead: `type` -> `type_`, while
/// parameter names still go through `make_ident` and can use `r#type`.
pub fn public_rust_name(name: &str) -> String {
    if is_rust_keyword_or_path_name(name) {
        format!("{name}_")
    } else {
        name.to_string()
    }
}

fn is_rust_keyword_or_path_name(name: &str) -> bool {
    matches!(
        name,
        "Self"
            | "abstract"
            | "as"
            | "async"
            | "await"
            | "become"
            | "box"
            | "break"
            | "const"
            | "continue"
            | "crate"
            | "do"
            | "dyn"
            | "else"
            | "enum"
            | "extern"
            | "false"
            | "final"
            | "fn"
            | "for"
            | "if"
            | "impl"
            | "in"
            | "let"
            | "loop"
            | "macro"
            | "match"
            | "mod"
            | "move"
            | "mut"
            | "override"
            | "priv"
            | "pub"
            | "ref"
            | "return"
            | "self"
            | "static"
            | "struct"
            | "super"
            | "trait"
            | "true"
            | "try"
            | "type"
            | "typeof"
            | "union"
            | "unsafe"
            | "unsized"
            | "use"
            | "virtual"
            | "where"
            | "while"
            | "yield"
    )
}

/// A single concrete parameter in an expanded signature.
#[derive(Clone, Debug, PartialEq)]
pub struct ConcreteParam {
    pub name: String,
    pub type_ref: TypeRef,
    /// Whether this param is variadic (only the last param can be).
    pub variadic: bool,
    /// `{@slice mode}` hint from the source [`ts_gen_model::ir::Param`], applied
    /// where this alternative's lowering is slice-shaped (see
    /// [`crate::typemap::param_slice_mode`]).
    pub slice_mode: Option<ts_gen_model::ir::SliceModeHint>,
}

/// One binding of a callable's IR overloads: its parameter list, paired
/// with a suffix that disambiguates it from its siblings in Rust.
///
/// The caller adds the suffix to a base name of its choosing (`new`,
/// `set_X`, `to_snake_case(js_name)`, `try_<name>`, etc.) and dedups
/// against the surrounding extern block's used-name set.
#[derive(Clone, Debug)]
pub struct ExpandedSignature {
    /// Index of the overload it expands.
    pub overload: usize,
    /// `_with_X` / `_with_X_and_Y` suffix — empty for the primary variant.
    pub name_suffix: String,
    /// Concrete params: an omittable one is given, and a `union` one is
    /// its arm.
    pub params: Vec<ConcreteParam>,
    /// The string constants its call passes, if any, which its wrapper
    /// bakes in (see [`FunctionSignature::literal`]): the positions render
    /// as `&str` in `params`.
    pub literal_arms: Vec<LiteralArm>,
    /// The literals the binding fills dictionary parameters with, where it
    /// has no cohort: `(position, field, literal)`.
    pub fills: Vec<(usize, String, String)>,
    /// The positions of dictionary parameters the binding makes itself,
    /// filled with constants alone: its wrapper drops them.
    pub made: Vec<usize>,
}

/// The string constants of an expansion's call: `(position, literal)`
/// pairs plus the overload it came from.
#[derive(Clone, Debug, PartialEq)]
pub struct LiteralArm {
    pub values: Vec<(usize, String)>,
    pub overload: usize,
}

/// The string constants of an extern binding's call: the binding takes
/// `&str` at `positions`, and the emitter adds an inline wrapper that
/// bakes the literals in and carries the public name.
#[derive(Clone, Debug, PartialEq)]
pub struct LiteralSpec {
    pub positions: Vec<usize>,
    /// `(literals in `positions` order, wrapper rust name)`.
    pub arms: Vec<(Vec<String>, String)>,
    /// What the private binding is named after: the cohort's own name
    /// (`get_time_zone_transition`) when one binding serves every arm,
    /// else the binding's first arm (`get_text`), since arms with
    /// different return types need a binding each.
    pub stem: String,
    /// The private binding's Rust name, `__<stem>`: the prefix keeps it
    /// apart from every public name, `_js_string` variants included.
    /// Declared once the callable's other private names are claimed (see
    /// [`build_signatures`]).
    pub binding: String,
    /// The dictionary field each of `positions` names, when the literals
    /// fill the parameters there rather than replace them: the wrapper
    /// keeps the parameter and passes a copy of it with the fields set.
    pub fields: Vec<String>,
    /// Those of `positions` whose parameter the wrapper drops, passing an
    /// object it makes with the fields set.
    pub made: Vec<usize>,
    /// The one arm is the binding's whole call, so its result reads as a
    /// plain binding's does.
    pub lone: bool,
}

impl LiteralSpec {
    fn new(positions: Vec<usize>, arms: Vec<(Vec<String>, String)>, stem: String) -> Self {
        Self {
            positions,
            arms,
            stem,
            binding: String::new(),
            fields: Vec::new(),
            made: Vec::new(),
            lone: false,
        }
    }

    /// The spec of a binding `name` filling `fills`, if any.
    fn filling(fills: &[(usize, String, String)], made: &[usize], name: &str) -> Option<Self> {
        (!fills.is_empty()).then(|| Self {
            fields: fills.iter().map(|f| f.1.clone()).collect(),
            made: made.to_vec(),
            ..Self::new(
                fills.iter().map(|f| f.0).collect(),
                vec![(
                    fills.iter().map(|f| f.2.clone()).collect(),
                    name.to_string(),
                )],
                name.to_string(),
            )
        })
    }

    /// The spec of a derived form (`try_`, `_promise`, `_js_string`): `f`
    /// renames every arm and the stem, so the derived binding pairs with
    /// its own arms.
    fn derive(&self, names: &mut LocalScope, f: &dyn Fn(&str) -> String) -> Self {
        let arms = self
            .arms
            .iter()
            .map(|(lits, name)| (lits.clone(), names.declare(&f(name), Suffix::Snake)))
            .collect();
        Self {
            fields: self.fields.clone(),
            made: self.made.clone(),
            lone: self.lone,
            ..Self::new(self.positions.clone(), arms, f(&self.stem))
        }
    }

    /// [`Self::derive`] for a twin made once the callable's bindings are
    /// named, which declares its own.
    pub(crate) fn twin(&self, names: &mut LocalScope, f: &dyn Fn(&str) -> String) -> Self {
        let mut spec = self.derive(names, f);
        spec.binding = names.declare(&format!("__{}", spec.stem), Suffix::Snake);
        spec
    }
}

/// A fully-resolved emitter input: an [`ExpandedSignature`] augmented with
/// the per-emit decisions (final Rust name, `catch`, `async`, return type,
/// doc, error type) that the per-callable layer made.
///
/// This is what concrete emitters (`generate_method`, etc.) consume. Build
/// via [`build_signatures`].
#[derive(Clone, Debug)]
pub struct FunctionSignature {
    /// Final Rust function name — already deduped against the extern block's
    /// used-names set.
    pub rust_name: String,
    /// JS function name, copied from the source for `js_name = "..."`.
    pub js_name: String,
    pub params: Vec<ConcreteParam>,
    /// Wrap return in `Result<T, ErrTy>`, or a [`PromiseForm::Value`]'s
    /// `Promise<T>` return in `Promise<T, ErrTy>`.
    pub catch: bool,
    /// How a promise return is bound. Under [`PromiseForm::Async`],
    /// `return_type` is the awaited `T`.
    pub form: PromiseForm,
    pub return_type: TypeRef,
    /// Lower eligible string leaves to `JsString` for the additive
    /// `_js_string` variant. Keeping this as metadata avoids representing a
    /// codegen-only choice as a user-resolvable [`TypeRef::Reference`].
    pub js_string_return: bool,
    /// Custom error type for the `Result` wrapper. `None` falls back to
    /// `JsValue` in [`to_return_type`].
    pub error_type: Option<TypeRef>,
    /// Doc comment — copied to every signature in the cohort.
    pub doc: Option<String>,
    /// Lexical body scope of the source-side method or function, used
    /// by codegen to resolve type-parameter references during emit.
    /// For non-generic callables this is just the enclosing scope.
    pub body_scope: ScopeId,
    /// Set when this binding stands for several overloads distinguished
    /// only by string-literal arguments; `rust_name` is then the first
    /// arm's wrapper name, and the extern itself is emitted privately as
    /// [`LiteralSpec::binding`].
    pub literal: Option<LiteralSpec>,
}

/// How a signature binds a promise return (see [`PromiseReturns`]).
#[derive(Clone, Debug, Default, PartialEq)]
pub enum PromiseForm {
    /// A sync return. A `Promise<T>` one, under
    /// [`PromiseReturns::Promise`], is a catching `Promise<T, E>` whose `T`
    /// lowers like a sync return.
    #[default]
    Value,
    /// An `async fn` returning the awaited value.
    Async,
    /// The sync `_promise` form beside an `async fn`: the promise itself,
    /// as a handle (`Promise<JsString>`) rejecting with what its `async fn`
    /// returns as `Err`.
    Handle(Throws),
}

impl FunctionSignature {
    pub fn is_async(&self) -> bool {
        self.form == PromiseForm::Async
    }
}

/// Recursively collect every in-scope type-parameter name reachable
/// from `ty`, in source-appearance order, deduped.
///
/// A name in `ty` is treated as a type parameter when the scope chain
/// resolves it to [`ts_gen_model::scope::Binding::TypeParam`]. Used
/// by `classes.rs` / `functions.rs` to compute the `<T: JsGeneric, …>`
/// declaration for each emitted method or type.
pub fn collect_type_params(
    ty: &TypeRef,
    cgctx: &CodegenContext<'_>,
    scope: ScopeId,
    out: &mut Vec<String>,
) {
    use ts_gen_model::scope::Binding;
    match ty {
        TypeRef::Reference {
            segments,
            generic_args,
        } => {
            // Bare single-segment refs may resolve to a type parameter.
            if segments.len() == 1 && generic_args.is_empty() {
                let name = &segments[0];
                if matches!(
                    cgctx.gctx.scopes.resolve_binding(scope, name),
                    Some(Binding::TypeParam)
                ) {
                    if !out.iter().any(|n| n == name) {
                        out.push(name.clone());
                    }
                    return;
                }
            }
            // Walk into generic args even when the head is a real type
            // (e.g. `Iterator<T>` — `T` may be a type param).
            for a in generic_args {
                collect_type_params(a, cgctx, scope, out);
            }
        }
        TypeRef::Array(inner) => {
            collect_type_params(inner, cgctx, scope, out);
        }
        TypeRef::Union(u) => {
            for m in u.members() {
                collect_type_params(m, cgctx, scope, out);
            }
        }
        TypeRef::Intersection(members) | TypeRef::Tuple(members) => {
            for m in members {
                collect_type_params(m, cgctx, scope, out);
            }
        }
        TypeRef::Function(sig) => {
            for p in &sig.params {
                collect_type_params(&p.type_ref, cgctx, scope, out);
            }
            collect_type_params(&sig.return_type, cgctx, scope, out);
        }
        // Leaves with no nested types — no-op.
        TypeRef::Boolean
        | TypeRef::Number
        | TypeRef::String
        | TypeRef::Template { .. }
        | TypeRef::BigInt
        | TypeRef::Void
        | TypeRef::Undefined
        | TypeRef::Null
        | TypeRef::Any
        | TypeRef::Unknown
        | TypeRef::Object
        | TypeRef::Symbol
        | TypeRef::ArrayBufferView
        | TypeRef::PropertyKey
        | TypeRef::TypedSlice(..)
        | TypeRef::AbiScalar(_)
        | TypeRef::StringLiteral(_)
        | TypeRef::NumberLiteral(_)
        | TypeRef::BooleanLiteral(_)
        | TypeRef::Never
        | TypeRef::KeyOf(_)
        | TypeRef::IndexedAccess(..)
        | TypeRef::Mapped(_)
        | TypeRef::ObjectLiteral(_)
        | TypeRef::Unresolved(_) => {}
    }
}

/// Index of the expansion that owns the unsuffixed name: the first
/// overload's shortest expansion, or a shorter expansion that is a prefix of
/// it. With `get(key, options: Required)` declared before
/// `get(key, options?)`, `(key)` owns `get` rather than the two-argument
/// form; a shorter expansion with different leading parameters
/// (`put(entries)` beside `put(key, value)`) doesn't displace the first
/// overload. The first `first_overload_len` entries of `sigs` are the first
/// overload's expansions. `None` when there is nothing to move.
pub(crate) fn primary_expansion(
    sigs: &[Vec<ConcreteParam>],
    first_overload_len: usize,
) -> Option<usize> {
    let anchor = (0..first_overload_len).min_by_key(|&i| sigs[i].len())?;
    let is_prefix_of_anchor = |sig: &[ConcreteParam]| {
        sig.len() < sigs[anchor].len() && concrete_params_eq(sig, &sigs[anchor][..sig.len()])
    };
    let primary = (0..sigs.len())
        .filter(|&i| is_prefix_of_anchor(&sigs[i]))
        .min_by_key(|&i| sigs[i].len())
        .unwrap_or(anchor);
    (primary != 0).then_some(primary)
}

/// One declared signature of a callable. A function's or method's
/// overloads are separate declarations, each with its own return type,
/// type parameters, JSDoc and `@throws`.
#[derive(Clone, Copy, Debug)]
pub struct Overload<'a> {
    pub params: &'a [Param],
    pub return_type: &'a TypeRef,
    /// The scope holding its `<T, ...>` bindings, which its types lower in.
    /// For non-generic callables this is just the enclosing scope.
    pub body_scope: ScopeId,
    /// Failure-mode info from its `@throws` JSDoc — see [`Throws`].
    ///
    /// Drives three orthogonal decisions:
    /// * `Throws::None` → catching variants use the default `JsValue`
    ///   error type. Sync callables get a `try_<name>` companion.
    /// * `Throws::Type(T)` → catching variants use `Result<_, T>`. Sync
    ///   callables still get the `try_<name>` companion (with the typed
    ///   error).
    /// * `Throws::Never` → caller declares the callable never throws.
    ///   Sync callables get *no* `try_` companion; a promise-returning
    ///   one drops `catch` and returns `T` or `Promise<T>`. A constructor
    ///   returns the type bare.
    pub throws: &'a Throws,
    /// Declared `async`: see [`CallableSpec::call_never_throws`].
    pub async_modifier: bool,
    /// Its doc comment, attached to each signature it expands to.
    pub doc: &'a Option<String>,
}

/// Per-callable input describing a JS callable that needs to be emitted as
/// one or more wasm-bindgen extern signatures. Pairs with [`build_signatures`].
///
/// All decisions about `try_` companions, `async fn` collapse, and `catch`
/// fall out of the kind + return type + throws annotation once these inputs
/// are available.
#[derive(Clone, Debug)]
pub struct CallableSpec<'a> {
    pub js_name: &'a str,
    /// The Rust name, when it is not derived from `js_name`, as for a
    /// default export.
    pub rust_name: Option<&'a str>,
    pub kind: SignatureKind,
    /// All overloads sharing this `js_name` — typically one element, but TS
    /// allows multiple overloaded declarations.
    pub overloads: &'a [Overload<'a>],
    /// Where its binding lives: the global object or a JS module.
    pub module: &'a ModuleContext,
}

impl CallableSpec<'_> {
    /// Whether calling `overload` never throws synchronously. A builtin or
    /// global callable, or one declared `async`, reports failure by
    /// rejecting the promise it returns, so its sync `_promise` form needs
    /// no `catch`. `@throws` on such a callable describes the rejection.
    fn call_never_throws(&self, overload: &Overload<'_>) -> bool {
        overload.async_modifier || self.module.is_builtin_or_global()
    }
}

/// Resolve a [`CallableSpec`] into the full set of [`FunctionSignature`]s
/// that should be emitted in the surrounding extern block.
///
/// Decisions made here:
///
/// * **Promise**: when [`SignatureKind::binds_promise`] and the return type
///   is `Promise<T>`, it is bound by [`PromiseReturns`], with no `try_`
///   companion in any mode:
///   * `Both`: an `async fn` with `catch: true`, carrying the unwrapped `T`
///     as `return_type`, and a sync `<name>_promise` sibling returning the
///     promise itself. The sibling catches a synchronous throw under
///     `--fallible`, unless the callable is a builtin or global one or
///     declared `async`, whose calls never throw.
///   * `Async`: the `async fn` alone.
///   * `Promise`: one catching binding returning `Promise<T, E>`. The
///     import starts the call eagerly, and a synchronous throw rejects the
///     promise.
/// * **`try_` companion**: for sync, non-setter, non-constructor callables,
///   each primary `name` gets a fallible `try_name` sibling.
/// * **Constructors catch by default**: `new` can throw in JS; the primary
///   signature is `catch: true` and there's no `try_` variant.
/// * **`Throws::Never`**: the caller declared the callable never throws
///   (`@throws {never}`). Sync callables get *no* `try_` companion, and a
///   promise-returning one drops `catch` and returns `T` or `Promise<T>`.
///   Constructors drop `catch` and return the type bare.
/// * **`never` returns**: a callable returning `never` (or `Promise<never>`)
///   never completes normally, so only its catching form is emitted, typed
///   `()`: the primary itself catches, under every policy, with no `try_`
///   twin; for `Promise<never>`, the promise forms awaiting `()`. It
///   overrides `@throws {never}`. Decided per expansion, so overloads that
///   return something else keep their usual forms.
/// * **Naming**: each surviving expansion gets `base + suffix` deduped against
///   `names`; `try_` variants prepend `try_` and declare again.
///
/// `expansions` are the bindings of the callable's IR overloads (see
/// [`crate::ir_callables`]), and `postfix` closes every primary name,
/// which the derived forms then build on (`list_typed`,
/// `list_typed_promise`, `try_list_typed`).
pub(crate) fn build_signatures(
    spec: &CallableSpec<'_>,
    expansions: Vec<ExpandedSignature>,
    postfix: &str,
    names: &mut LocalScope,
    cgctx: Option<&CodegenContext<'_>>,
) -> Vec<FunctionSignature> {
    let base = spec
        .rust_name
        .map_or_else(|| base_rust_name(spec.js_name, spec.kind), ident_chars);

    let per_mono = CodegenContext::generic_mono(cgctx);
    let fallible = cgctx.is_some_and(|ctx| ctx.fallible);
    let promise_returns = cgctx.map_or(PromiseReturns::default(), |ctx| ctx.promise_returns);
    let mut out = Vec::with_capacity(expansions.len());

    // One emitted binding per expansion. One passing string constants
    // takes them as `&str`, privately, under a wrapper of its name.
    struct Unit {
        params: Vec<ConcreteParam>,
        overload: usize,
        primary_name: String,
        literal: Option<LiteralSpec>,
    }
    let mut units: Vec<Unit> = Vec::new();
    for exp in expansions {
        let candidate = public_rust_name(&format!(
            "{}{postfix}",
            join_suffix(&base, &exp.name_suffix)
        ));
        let name = names.declare(&candidate, Suffix::Snake);
        let Some(arm) = exp.literal_arms.first() else {
            units.push(Unit {
                params: exp.params,
                overload: exp.overload,
                literal: LiteralSpec::filling(&exp.fills, &exp.made, &name),
                primary_name: name,
            });
            continue;
        };
        let (positions, literals): (Vec<usize>, Vec<String>) = arm.values.iter().cloned().unzip();
        let mut params = exp.params;
        for &i in &positions {
            params[i].type_ref = match params[i].type_ref {
                TypeRef::NumberLiteral(_) => TypeRef::Number,
                TypeRef::BooleanLiteral(_) => TypeRef::Boolean,
                _ => TypeRef::String,
            };
        }
        units.push(Unit {
            params,
            overload: exp.overload,
            literal: Some(LiteralSpec {
                lone: true,
                ..LiteralSpec::new(positions, vec![(literals, name.clone())], name.clone())
            }),
            primary_name: name,
        });
    }

    for unit in units {
        let Unit {
            params: exp_params,
            overload,
            primary_name,
            literal,
        } = unit;
        let overload = spec.overloads[overload];
        let scope = overload.body_scope;
        let error_type = overload.throws.as_type();
        let promise =
            spec.kind.binds_promise() && overload.return_type.as_promise_inner().is_some();
        // Under `PromiseReturns::Promise` it is returned as `Promise<T, E>`
        // from a catching import, which starts the call eagerly and folds
        // a synchronous throw into the rejection. Otherwise an `async fn`
        // returns the awaited value.
        let is_async = promise && promise_returns != PromiseReturns::Promise;
        // A `never` return (awaited, for `Promise<never>`) means the call
        // never completes normally: it throws, rejects or does not return.
        // Only the catching form is emitted, under the bare name (`try_`
        // marks a twin, and there is none), with `()` as its success type.
        let never_returns = spec.kind.allows_try_variant()
            && (overload.return_type == &TypeRef::Never
                || promise && overload.return_type.as_promise_inner() == Some(&TypeRef::Never));
        let return_type = match (overload.return_type.as_promise_inner(), never_returns) {
            (Some(_), true) if is_async => TypeRef::Void,
            (Some(awaited), false) if is_async => awaited.clone(),
            (None, true) => TypeRef::Void,
            _ => overload.return_type.clone(),
        };
        // `Throws::Never` suppresses every fallible form, constructors
        // included: `new` can throw in JS, so the default is to catch, but a
        // declaration saying it does not is honored like any other member.
        // A `never` return contradicts it and wins.
        let nothrow = overload.throws.is_never() && !never_returns;
        // A sync callable that can throw gets a catching form: as the
        // `try_` companion by default, or as the primary itself under
        // `--fallible` or when it returns `never`.
        let sync_fallible = !promise && !nothrow && spec.kind.allows_try_variant();
        let primary_is_catching = fallible || never_returns;
        let allow_try = sync_fallible && !primary_is_catching;
        out.reserve(match (allow_try, per_mono) {
            (true, true) => 4,
            (true, false) | (false, true) => 2,
            (false, false) => 1,
        });
        // Derived forms (`_promise`, `try_`) name their wrappers off each
        // arm's wrapper name, so the extern keeps pairing with its arms.
        let derive = |names: &mut LocalScope, f: &dyn Fn(&str) -> String| {
            literal.as_ref().map(|spec| spec.derive(names, f))
        };
        let primary_literal = literal.clone();

        // Primary variant catches when:
        // * the kind catches by default (constructors), OR
        // * it returns a promise — *unless* `Throws::Never` opts out of either, OR
        // * it's sync and can throw, under `--fallible` or returning `never`.
        let primary_catches = (!nothrow && (spec.kind.always_catches() || promise))
            || (sync_fallible && primary_is_catching);
        let primary = FunctionSignature {
            rust_name: primary_name.clone(),
            js_name: spec.js_name.to_string(),
            params: exp_params.clone(),
            catch: primary_catches,
            form: match is_async {
                true => PromiseForm::Async,
                false => PromiseForm::Value,
            },
            return_type: return_type.clone(),
            js_string_return: false,
            error_type: if primary_catches {
                error_type.cloned()
            } else {
                None
            },
            doc: overload.doc.clone(),
            body_scope: scope,
            literal: primary_literal,
        };
        push_with_js_string_return(&mut out, primary, names, cgctx, scope);

        // An `async fn` import only calls JS when first polled, so a
        // caller that needs the call started now (handing the promise
        // to `waitUntil`, gating a constructor on it, racing it) gets
        // the un-awaited form too. Rejection travels inside the
        // returned promise; `catch` here covers only a synchronous
        // throw, which the sync-callable policy decides, unless the
        // call cannot throw synchronously at all.
        if is_async && promise_returns == PromiseReturns::Both {
            let promise_literal = derive(names, &|n| format!("{n}_promise"));
            let promise_name = match &promise_literal {
                Some(l) => l.arms[0].1.clone(),
                None => names.declare(&format!("{primary_name}_promise"), Suffix::Snake),
            };
            let promise_catches = !nothrow
                && !spec.call_never_throws(&overload)
                && fallible
                && spec.kind.allows_try_variant();
            out.push(FunctionSignature {
                rust_name: promise_name,
                js_name: spec.js_name.to_string(),
                params: exp_params.clone(),
                catch: promise_catches,
                form: PromiseForm::Handle(match nothrow {
                    true => Throws::Never,
                    false => overload.throws.clone(),
                }),
                return_type: if never_returns {
                    awaiting_void(overload.return_type)
                } else {
                    overload.return_type.clone()
                },
                js_string_return: false,
                error_type: if promise_catches {
                    error_type.cloned()
                } else {
                    None
                },
                doc: overload.doc.clone(),
                body_scope: scope,
                literal: promise_literal,
            });
        }

        if allow_try {
            let try_literal = derive(names, &|n| format!("try_{n}"));
            let try_name = match &try_literal {
                Some(l) => l.arms[0].1.clone(),
                None => names.declare(&format!("try_{primary_name}"), Suffix::Snake),
            };
            let try_sig = FunctionSignature {
                rust_name: try_name,
                js_name: spec.js_name.to_string(),
                params: exp_params,
                catch: true,
                form: PromiseForm::Value,
                return_type: return_type.clone(),
                js_string_return: false,
                error_type: error_type.cloned(),
                doc: overload.doc.clone(),
                body_scope: scope,
                literal: try_literal,
            };
            push_with_js_string_return(&mut out, try_sig, names, cgctx, scope);
        }
    }

    // A `null` arm outside a literal cohort binds `__<name>` too (see
    // `null_arms`). Claim those first, so a cohort's binding never takes
    // one: `f(x: T | null)` beside `f(kind: "a" | "b", x: T | null)`
    // would otherwise bind `__f_with_null` twice.
    for sig in &out {
        let wrapped = sig.params.iter().any(|p| {
            p.type_ref == TypeRef::Null
                || cgctx.is_some_and(|c| takes_union_alias(p, c, sig.body_scope))
        });
        if sig.literal.is_none() && wrapped {
            names.claim(format!("__{}", sig.rust_name));
        }
    }
    for sig in &mut out {
        if let Some(spec) = &mut sig.literal {
            spec.binding = names.declare(&format!("__{}", spec.stem), Suffix::Snake);
        }
    }
    out
}

/// `Promise<never>` → `Promise<void>`: the `_promise` form of a
/// `Promise<never>` callable, typed like its `async fn`'s `()`.
fn awaiting_void(promise: &TypeRef) -> TypeRef {
    match promise {
        TypeRef::Reference { segments, .. } => TypeRef::Reference {
            segments: segments.clone(),
            generic_args: vec![TypeRef::Void],
        },
        other => other.clone(),
    }
}

/// `base` with an expansion's `_with_…` suffix. A base that already reads
/// `with` (`with`, `set_with`) continues with `_and_` instead, so
/// `with(fields, options?)` gives `with_and_options` rather than
/// `with_with_options`.
pub(crate) fn join_suffix(base: &str, suffix: &str) -> String {
    match suffix.strip_prefix("_with_") {
        Some(rest) if base == "with" || base.ends_with("_with") => format!("{base}_and_{rest}"),
        _ => format!("{base}{suffix}"),
    }
}

/// Whether `param` takes a named union alias whole, as `impl Into<Alias>`,
/// which an inline wrapper converts (see [`super::null_arms`]). Under
/// per-monomorphization the extern takes the alias's trait itself.
fn takes_union_alias(param: &ConcreteParam, cgctx: &CodegenContext<'_>, scope: ScopeId) -> bool {
    !param.variadic
        && param.type_ref.split_empties().is_none()
        && cgctx
            .union_alias(&param.type_ref, scope)
            .is_some_and(|alias| alias.kind.is_none())
}

fn push_with_js_string_return(
    out: &mut Vec<FunctionSignature>,
    sig: FunctionSignature,
    names: &mut LocalScope,
    cgctx: Option<&CodegenContext<'_>>,
    scope: ScopeId,
) {
    let value = match sig.form {
        PromiseForm::Value => sig
            .return_type
            .as_promise_inner()
            .unwrap_or(&sig.return_type),
        _ => &sig.return_type,
    };
    let has_js_return = cgctx.is_some_and(|ctx| {
        ctx.experimental_generic_mono
            && (typemap::has_mono_js_string_return(value, ctx, scope)
                || typemap::is_mono_string_list_return(value, ctx, scope))
    });
    out.push(sig.clone());
    if has_js_return {
        let mut js_sig = sig;
        // A literal cohort's wrappers carry the arms' names, so each arm
        // gets its own `_js_string` sibling; the binding is named for the
        // first.
        match &mut js_sig.literal {
            Some(spec) => {
                *spec = spec.derive(names, &|n| format!("{n}_js_string"));
                js_sig.rust_name = spec.arms[0].1.clone();
            }
            None => {
                js_sig.rust_name =
                    names.declare(&format!("{}_js_string", js_sig.rust_name), Suffix::Snake);
            }
        }
        js_sig.js_string_return = true;
        out.push(js_sig);
    }
}

/// Compute `_with_X` / `_with_X_and_Y` suffixes across a cohort of expanded
/// signatures. Returns one suffix string per input. The first variant
/// (or the only one if there's a single signature) gets `""`.
///
/// Wraps the existing [`compute_rust_names`] helper, then extracts the
/// suffixes by stripping a shared base prefix. We compute against a
/// non-empty placeholder base because `compute_rust_names` was originally
/// designed to produce full names.
pub(crate) fn compute_suffixes(expansions: &[Vec<ConcreteParam>]) -> Vec<String> {
    compute_suffixes_by(expansions, &|_| false)
}

/// [`compute_suffixes`] for a callable's own parameters, whose
/// dictionary arms are named by parameter (see [`compute_rust_names`]).
pub(crate) fn compute_suffixes_in(
    expansions: &[Vec<ConcreteParam>],
    cgctx: &CodegenContext<'_>,
    scope: ScopeId,
) -> Vec<String> {
    compute_suffixes_by(expansions, &|ty| is_dictionary_type(ty, cgctx, scope))
}

/// Whether a type is a dictionary, for [`compute_rust_names`].
type Dictionaries<'a> = &'a dyn Fn(&TypeRef) -> bool;

/// A reference to a dictionary interface (an options bag).
fn is_dictionary_type(ty: &TypeRef, cgctx: &CodegenContext<'_>, scope: ScopeId) -> bool {
    let core = ty.split_empties().map(|(core, _)| core);
    let TypeRef::Reference { segments, .. } = core.as_ref().unwrap_or(ty) else {
        return false;
    };
    let [name] = segments.as_slice() else {
        return false;
    };
    cgctx
        .gctx
        .scopes
        .resolve(scope, name)
        .is_some_and(|id| match &cgctx.gctx.get_type(id).kind {
            ts_gen_model::ir::TypeKind::Interface(i) => {
                i.classification == ts_gen_model::ir::InterfaceClassification::Dictionary
            }
            ts_gen_model::ir::TypeKind::DiscriminatedUnion(_) => true,
            _ => false,
        })
}

fn compute_suffixes_by(
    expansions: &[Vec<ConcreteParam>],
    dictionary: Dictionaries<'_>,
) -> Vec<String> {
    // Use a placeholder base — `BASE` is just a prefix that won't appear in
    // any param name, so we can safely strip it back off.
    const BASE: &str = "BASE";
    compute_rust_names(BASE, expansions, dictionary)
        .into_iter()
        .map(|name| {
            // `compute_rust_names` returns either `BASE` (primary, no suffix)
            // or `BASE_with_X[_and_Y]` (variant). Strip the base; what's
            // left including the leading `_` is the suffix.
            name.strip_prefix(BASE).unwrap_or(&name).to_string()
        })
        .collect()
}

/// Check if two expanded concrete param lists are identical.
fn concrete_params_eq(a: &[ConcreteParam], b: &[ConcreteParam]) -> bool {
    a.len() == b.len()
        && a.iter().zip(b.iter()).all(|(pa, pb)| {
            pa.name == pb.name && pa.type_ref == pb.type_ref && pa.variadic == pb.variadic
        })
}

/// The most alternatives a union alias's target may fan out into, above
/// which the alias has no enum of its own.
const FLATTEN_ALTERNATIVE_LIMIT: usize = 8;

/// The most bindings the `union` parameters of one overload expand to,
/// above which each is taken whole.
pub(crate) const CARTESIAN_PRODUCT_LIMIT: usize = 64;

/// The alternatives a union alias's target fans out into, nested union
/// aliases included, each with the empties it admits; `None` above
/// [`FLATTEN_ALTERNATIVE_LIMIT`]. [`CodegenContext::union_alias`] builds
/// the alias's enum from these.
pub(crate) fn union_alias_alternatives(
    target: &TypeRef,
    cgctx: &CodegenContext<'_>,
    scope: ScopeId,
) -> Option<Vec<TypeRef>> {
    let mut out = Vec::new();
    flatten_into(target, Some(cgctx), scope, &mut out).then_some(out)
}

/// `ArrayBuffer | ArrayBufferView`, the IR's `buffer`.
pub(crate) fn buffer_union() -> TypeRef {
    TypeRef::union([TypeRef::ident("ArrayBuffer"), TypeRef::ArrayBufferView])
}

pub(crate) fn is_buffer(ty: &TypeRef) -> bool {
    *ty == buffer_union()
}

/// Whether `ty` is the two classes of a `buffer`, or an alias of them.
pub(crate) fn names_buffer(
    ty: &TypeRef,
    cgctx: Option<&CodegenContext<'_>>,
    scope: ScopeId,
) -> bool {
    let (mut t, mut at) = (ty.clone(), scope);
    for _ in 0..8 {
        if super::ir_types::buffer_pair(&t) {
            return true;
        }
        let TypeRef::Reference {
            segments,
            generic_args,
        } = &t
        else {
            return false;
        };
        if !generic_args.is_empty() {
            return false;
        }
        let Some((target, s)) = cgctx.and_then(|c| c.resolve_alias(&segments.join("."), at)) else {
            return false;
        };
        (t, at) = (target.into_owned(), s);
    }
    false
}

/// Push every flatten-alternative for `ty` into `out`. Returns
/// `false` the first time the running total exceeds
/// [`FLATTEN_ALTERNATIVE_LIMIT`], short-circuiting the recursion
/// so a 1000-member union doesn't materialise every member just
/// to be discarded.
///
/// `out` may contain garbage on early-return (partial fan-out).
/// Callers ignore `out` entirely when `false` is returned.
fn flatten_into(
    ty: &TypeRef,
    cgctx: Option<&CodegenContext<'_>>,
    scope: ScopeId,
    out: &mut Vec<TypeRef>,
) -> bool {
    if out.len() > FLATTEN_ALTERNATIVE_LIMIT {
        return false;
    }
    match ty {
        // A union admitting empties fans out the rest and keeps the empties
        // on each alternative. An alternative admitting empties of its own
        // (through an alias) merges them in.
        TypeRef::Union(_) if let Some((core, n)) = ty.split_empties() => {
            let mut alts = Vec::new();
            if !flatten_into(&core, cgctx, scope, &mut alts) {
                return false;
            }
            out.extend(alts.into_iter().map(|alt| alt.with_empties(n)));
            true
        }

        // Unions fan out into each member recursively. Short-circuit
        // as soon as the limit trips so a huge union doesn't pay for
        // members beyond the cap.
        TypeRef::Union(u) => {
            for m in u.members() {
                if !flatten_into(m, cgctx, scope, out) {
                    return false;
                }
            }
            true
        }

        // References without arguments, bare or qualified (`Ns.Alias`):
        // resolve through aliases, then re-flatten.
        //
        // The target flattens in the alias's own scope, but its
        // alternatives lower from the use site's. Where the use site
        // reads one of their names differently (a namespace shadowing
        // it), the alias stays whole instead, and lowers from its own
        // scope.
        TypeRef::Reference {
            segments,
            generic_args,
        } if generic_args.is_empty() => {
            if let Some(c) = cgctx {
                if let Some((target, alias_scope)) = c.resolve_alias(&segments.join("."), scope) {
                    let start = out.len();
                    if !flatten_into(&target, cgctx, alias_scope, out) {
                        return false;
                    }
                    if !out[start..]
                        .iter()
                        .all(|alt| c.resolves_alike(alt, alias_scope, scope))
                    {
                        out.truncate(start);
                        out.push(ty.clone());
                    }
                    return true;
                }
            }
            out.push(ty.clone());
            true
        }

        // Generic alias instantiations substitute their arguments, then
        // re-flatten from the use site, where the arguments were written.
        TypeRef::Reference { .. } => {
            if let Some(c) = cgctx {
                if let Some(target) = c.resolve_alias_instance(ty, scope) {
                    return flatten_into(&target, cgctx, scope, out);
                }
            }
            out.push(ty.clone());
            true
        }

        // `PropertyKey` fans out like the union it abbreviates.
        TypeRef::PropertyKey => flatten_into(
            &TypeRef::union(TypeRef::property_key_members()),
            cgctx,
            scope,
            out,
        ),

        // Everything else is terminal — generic containers are not
        // distributive (`Array<A | B>` and `Record<K, A | B>` are
        // single parameter shapes, not overloads), and TS spelling
        // controls Rust outer lowering rather than fanning out into
        // alternative forms.
        _ => {
            out.push(ty.clone());
            true
        }
    }
}

/// Compute candidate Rust names for a set of signatures sharing the same JS name.
///
/// Follows the wasm-bindgen webidl naming convention:
/// - The first signature gets the base name
/// - Other signatures get `_with_` / `_and_` suffixes
/// - When two sigs differ at a param position:
///   - If they have different param names (optional expansion / overload), use the param name
///   - If they have the same param name but different types (union expansion),
///     use the type's snake_case name
///
/// Variadic params participate in naming — if a signature has a trailing variadic
/// that others lack, the param name is used as a suffix.
///
/// These are candidate names — the caller declares them in the block's `LocalScope` for
/// final uniqueness within the extern block.
fn compute_rust_names(
    base_name: &str,
    signatures: &[Vec<ConcreteParam>],
    dictionary: Dictionaries<'_>,
) -> Vec<String> {
    if signatures.len() == 1 {
        return vec![base_name.to_string()];
    }

    // Compute the number of params to trim from each end — params that are
    // identical across ALL signatures at the same offset don't disambiguate.
    //
    // This handles two cases that pure positional comparison misses:
    // - Variadic params anchored at the end (e.g. `(data)` vs `(label, data)`)
    // - Shared leading params (e.g. `(callback)` vs `(callback, msDelay)`)
    //
    // Only the "middle" params that differ contribute to naming suffixes.
    let (trim_start, trim_end) = compute_trim(signatures);

    // Greedy single-pass naming: the first signature with a given
    // candidate suffix keeps it; subsequent siblings whose
    // type-name-driven suffix would collide retry the offending
    // position using the param-name path instead. This replaces
    // numeric dedup (`_with_record` + `_with_record_2`) with
    // semantic disambiguation (`_with_record` + `_with_context`).
    let mut names = Vec::with_capacity(signatures.len());
    let mut used = LocalScope::default();
    let is_null = |p: &ConcreteParam| matches!(p.type_ref, TypeRef::Null);
    // `_with_null` names the arm when one parameter admits `null`; with more,
    // each is named for its parameter (`_with_value_null`).
    let null_positions: std::collections::HashSet<usize> = signatures
        .iter()
        .flat_map(|sig| sig.iter().enumerate().filter(|(_, p)| is_null(p)))
        .map(|(i, _)| i)
        .collect();

    // The first signature gets the base name without any suffix; the
    // caller has already moved the primary to the front.
    names.push(base_name.to_string());
    used.claim(base_name);

    // A parameter's only dictionary arm is the parameter spelled out, so
    // it takes the parameter's name; two dictionaries are told apart by type.
    let sole_dictionary = |abs_idx: usize, param: &ConcreteParam| {
        dictionary(&param.type_ref)
            && signatures
                .iter()
                .filter_map(|sig| sig.get(abs_idx))
                .filter(|p| p.name == param.name && dictionary(&p.type_ref))
                .all(|p| p.type_ref == param.type_ref)
    };
    let plan = |sig_idx: usize, sig: &[ConcreteParam]| -> (Vec<SuffixPart>, Vec<SuffixPart>) {
        // Compute per-position suffix parts, each tagged with whether
        // the suffix used the type-name (which is collision-prone) or
        // the param-name (uniquely identifying). On collision the
        // type-name-tagged parts get rewritten to param-name during
        // the post-collision retry.
        //
        // `added` keeps only the positions where this signature departs
        // from the bare form, so a variant is named for what it adds:
        // `until_with_options` beside `until(other)`, not
        // `until_with_plain_date_and_options`. `parts` keeps every
        // position that differs from some sibling, the fallback when the
        // shorter name is taken.
        let mut parts: Vec<SuffixPart> = Vec::new();
        let mut added: Vec<SuffixPart> = Vec::new();
        let primary = &signatures[0];

        let end = if sig.len() >= trim_end {
            sig.len() - trim_end
        } else {
            // Signature is shorter than the shared suffix — don't trim
            sig.len()
        };
        let start = trim_start.min(end);

        for (param_idx, param) in sig[start..end].iter().enumerate() {
            let abs_idx = start + param_idx;

            let mut any_different = false;
            let mut any_same_name_different_type = false;

            for (other_idx, other) in signatures.iter().enumerate() {
                if other_idx == sig_idx {
                    continue;
                }
                match other.get(abs_idx) {
                    // A `null` arm names itself, not the arms beside it.
                    Some(other_param) if is_null(other_param) && !is_null(param) => {}
                    Some(other_param) => {
                        if other_param.name == param.name && other_param.type_ref != param.type_ref
                        {
                            any_same_name_different_type = true;
                            any_different = true;
                        } else if other_param.name != param.name {
                            any_different = true;
                        }
                    }
                    None => {
                        // Other sig doesn't have this param
                        any_different = true;
                    }
                }
            }

            if !any_different {
                continue;
            }

            let param_snake = snake_ident(&param.name);
            let (text, from_type) = if is_null(param) && null_positions.len() > 1 {
                (format!("{param_snake}_null"), false)
            } else if is_null(param) {
                ("null".to_string(), false)
            } else if any_same_name_different_type && sole_dictionary(abs_idx, param) {
                (param_snake.clone(), false)
            } else if any_same_name_different_type {
                (type_snake_name(&param.type_ref), true)
            } else {
                (param_snake.clone(), false)
            };
            let part = SuffixPart {
                text,
                from_type,
                param_snake,
            };
            match primary.get(abs_idx) {
                // A position the primary lacks is named by its parameter,
                // so `str` never names different parameters in sibling
                // names: `new_with_str(url, base: &str)` would read as the
                // `url: &str` form.
                None if part.from_type => added.push(SuffixPart {
                    text: part.param_snake.clone(),
                    from_type: false,
                    param_snake: part.param_snake.clone(),
                }),
                None => added.push(part.clone()),
                Some(p)
                    if p.name != param.name
                        || p.type_ref != param.type_ref
                        || p.variadic != param.variadic =>
                {
                    added.push(part.clone())
                }
                Some(_) => {}
            }
            parts.push(part);
        }
        (added, parts)
    };
    let plans: Vec<(Vec<SuffixPart>, Vec<SuffixPart>)> = signatures
        .iter()
        .enumerate()
        .skip(1)
        .map(|(i, sig)| plan(i, sig))
        .collect();
    // A name for what a variant adds is only kept where no sibling adds
    // the same: `compare(one, two)` over two unions gives
    // `compare_with_str_and_plain_date` and `compare_with_plain_date_and_str`,
    // not one `compare_with_str` and a longer other.
    let mut added_names: std::collections::HashMap<String, usize> = Default::default();
    for (added, _) in &plans {
        if !added.is_empty() {
            *added_names
                .entry(compose_name(base_name, added, NamingStrategy::Greedy))
                .or_default() += 1;
        }
    }

    for (added, parts) in plans {
        // Assemble the candidate name. If it collides with a sibling
        // already in `used`, retry the type-name parts by prepending
        // the param name. The retry runs at most twice — once
        // upgrading the entire suffix to the param-name path, once
        // upgrading param-name to param-name + flavor. Anything past
        // that returns to numeric dedup as the last-resort safety
        // net.
        let mut name = compose_name(base_name, &added, NamingStrategy::Greedy);
        if added.is_empty() || added_names[&name] > 1 || used.contains(&name) {
            name = compose_name(base_name, &parts, NamingStrategy::Greedy);
        }
        if used.contains(&name) {
            // Strategy 1: every type-name part adopts its param-name
            // prefix. The fanned side keeps its flavor as a suffix.
            name = compose_name(base_name, &parts, NamingStrategy::ParamNamePlusFlavor);
        }
        // Strategy 2: numeric fallback. Unlikely to fire in practice —
        // the param-name + flavor form is already very specific.
        names.push(used.declare(&name, Suffix::Snake));
    }

    names
}

/// How [`compute_rust_names`] assembles a name from its per-position
/// [`SuffixPart`] list. Used to retry name composition when a
/// greedy first-pass name collides with a sibling.
enum NamingStrategy {
    /// Use each part's chosen `text` as-is (`_with_record`,
    /// `_with_context`). The greedy default.
    Greedy,
    /// Prefer the **param name** for every part that originally came
    /// from the type-name path, suffixed with the ABI flavor when
    /// the part marks itself as a fan-out variant. This is the
    /// collision-rescue path: `_with_context_record` /
    /// `_with_default_value_js_string` over numeric dedup.
    ParamNamePlusFlavor,
}

fn compose_name(
    base_name: &str,
    parts: &[impl SuffixPartView],
    strategy: NamingStrategy,
) -> String {
    let mut name = base_name.to_string();
    let mut first = true;
    for p in parts {
        if first {
            name.push_str("_with_");
            first = false;
        } else {
            name.push_str("_and_");
        }
        let chunk = match strategy {
            NamingStrategy::Greedy => p.greedy_text().to_string(),
            NamingStrategy::ParamNamePlusFlavor => p.param_name_plus_flavor(),
        };
        name.push_str(&chunk);
    }
    name
}

/// One position's contribution to a `_with_<…>_and_<…>` suffix.
/// Created by [`compute_rust_names`] and consumed by [`compose_name`]
/// for greedy-then-retry naming.
#[derive(Clone)]
struct SuffixPart {
    /// The greedy first-pass token (`record`, `context`, `flag_key`,
    /// …). Comes from `type_snake_name` for union differences, from
    /// the param name for optional / overload differences.
    text: String,
    /// `true` when [`text`] came from `type_snake_name`. Type-name
    /// suffixes (e.g. two `Record<X,Y>` / `Record<X,Z>` args both
    /// snake-casing to `record`) are the collision-prone ones and
    /// get rewritten on retry.
    from_type: bool,
    /// Param name in snake_case — the retry fallback that replaces
    /// the type-name path on greedy-collision.
    param_snake: String,
}

impl SuffixPartView for SuffixPart {
    fn greedy_text(&self) -> &str {
        &self.text
    }
    fn param_name_plus_flavor(&self) -> String {
        if !self.from_type {
            // Originally param-name driven — no upgrade needed.
            self.text.clone()
        } else {
            // Type-name driven and lost on collision — swap in the
            // param name. The original type-name token (`record`,
            // `js_string`, …) becomes the secondary modifier so the
            // resulting suffix carries both axes.
            format!("{}_{}", self.param_snake, self.text)
        }
    }
}

/// Read-only view of the suffix part fields needed by
/// [`compose_name`]. Lets the assembly step stay strategy-agnostic.
trait SuffixPartView {
    fn greedy_text(&self) -> &str;
    fn param_name_plus_flavor(&self) -> String;
}

/// Compute how many params to trim from the start and end of all signatures.
///
/// A param at offset `i` from the start is "shared" if ALL signatures have
/// length > i and the param at position `i` is identical (same name, type,
/// variadic) across all signatures. Similarly from the end.
fn compute_trim(signatures: &[Vec<ConcreteParam>]) -> (usize, usize) {
    let min_len = signatures.iter().map(|s| s.len()).min().unwrap_or(0);

    // Trim from start: count matching prefix across all signatures
    let mut trim_start = 0;
    for i in 0..min_len {
        let first = &signatures[0][i];
        if signatures[1..].iter().all(|sig| sig[i] == *first) {
            trim_start += 1;
        } else {
            break;
        }
    }

    // Trim from end: count matching suffix across all signatures
    let mut trim_end = 0;
    for i in 0..min_len {
        let first = &signatures[0][signatures[0].len() - 1 - i];
        if signatures[1..]
            .iter()
            .all(|sig| sig[sig.len() - 1 - i] == *first)
        {
            trim_end += 1;
        } else {
            break;
        }
    }

    // Don't let trims overlap
    if trim_start + trim_end > min_len {
        trim_end = min_len - trim_start;
    }

    (trim_start, trim_end)
}

/// Get a short snake_case name for a TypeRef, used in `_with_` suffixes.
///
/// Names mirror the **Rust** lowering of the type rather than the
/// TypeScript spelling, so the resulting suffix matches what callers
/// see in their function signatures:
///
/// | TypeScript      | Rust (arg)      | Suffix          |
/// | --------------- | --------------- | --------------- |
/// | `string`, `"x"` | `&str`          | `str`           |
/// | `number`, `1`   | `f64`           | `f64`           |
/// | `boolean`, `true` | `bool`        | `bool`          |
/// | `Array<T>`      | `&[T]`          | `slice`         |
/// | `T[]`           | `&[T]`          | `slice`         |
/// | `Uint8Array`    | `&Uint8Array`   | `uint8_array`   |
/// | `MyType`        | `&MyType`       | `my_type`       |
/// | `A.X`           | `&a::X`         | `a_x`           |
///
/// Named references (built-ins and user types) snake-case their path,
/// `A.X` → `a_x` — type args don't participate in the suffix. The named
/// JS types (`Uint8Array`, `Headers`, …) double as Rust types in
/// the generated bindings, so the snake-cased JS name *is* the
/// Rust spelling.
///
/// `ArrayBufferView` is a synthetic union that lowers to `&Object` /
/// `Uint8Array` depending on position; `typed_array` is short for
/// "any concrete typed-array" which captures both arms.
fn type_snake_name(ty: &TypeRef) -> String {
    match ty {
        TypeRef::String | TypeRef::StringLiteral(_) => "str".to_string(),
        TypeRef::Number | TypeRef::NumberLiteral(_) => "f64".to_string(),
        TypeRef::Boolean | TypeRef::BooleanLiteral(_) => "bool".to_string(),
        TypeRef::BigInt => "big_int".to_string(),
        TypeRef::Symbol => "symbol".to_string(),
        TypeRef::Void | TypeRef::Undefined => "undefined".to_string(),
        TypeRef::Null => "null".to_string(),
        TypeRef::Any | TypeRef::Unknown => "js_value".to_string(),
        TypeRef::Object => "object".to_string(),
        TypeRef::ArrayBufferView => "typed_array".to_string(),
        ty if is_buffer(ty) => "buffer".to_string(),
        TypeRef::Union(_) if let Some((core, _)) = ty.split_empties() => type_snake_name(&core),
        TypeRef::Union(_) | TypeRef::PropertyKey => "js_value".to_string(),
        // Snake-case every segment of a named reference, so `A.X` is
        // `a_x` like its Rust path `a::X`. Type args don't participate in
        // `_with_` suffixes. A synthesised `Array<T>` / `ReadonlyArray<T>`
        // reference lowers to the slice form like the parse-normalised
        // `TypeRef::Array`, so it shares the `slice` suffix.
        TypeRef::Reference { segments, .. } => {
            if let [head] = segments.as_slice() {
                if head == "Array" || head == "ReadonlyArray" {
                    return "slice".to_string();
                }
            }
            segments
                .iter()
                .map(|s| to_snake_case(s))
                .collect::<Vec<_>>()
                .join("_")
        }
        TypeRef::Array(_) | TypeRef::TypedSlice(..) => "slice".to_string(),
        TypeRef::Function(_) => "function".to_string(),
        _ => "js_value".to_string(),
    }
}

// ─── Shared codegen helpers ─────────────────────────────────────────

/// Convert concrete params to a `fn` parameter token stream.
///
/// Handles variadic params with `&[JsValue]`. The output is for extern
/// declarations: a parameter with a non-default slice mode carries
/// `#[wasm_bindgen(slice = ..)]` (see [`typemap::param_slice_mode`]).
pub fn generate_concrete_params(
    params: &[ConcreteParam],
    cgctx: Option<&CodegenContext<'_>>,
    scope: ScopeId,
    from_module: &ts_gen_model::ir::ModuleContext,
) -> TokenStream {
    let items: Vec<_> = params
        .iter()
        .zip(param_idents(params, cgctx))
        .map(|(p, name)| {
            let attr = param_attr(p, cgctx, scope);
            let ty = if p.variadic {
                quote! { &[JsValue] }
            } else if matches!(p.type_ref, TypeRef::Null) {
                super::null_arms::marker()
            } else {
                let ty = typemap::to_syn_type(
                    &p.type_ref,
                    TypePosition::ARGUMENT,
                    cgctx,
                    scope,
                    from_module,
                );
                mut_view(p, ty, cgctx, scope)
            };
            quote! { #attr #name: #ty }
        })
        .collect();

    quote! { #(#items),* }
}

/// One ident per parameter, numbered where names collide once sanitised
/// (`a` / `$a` → `a` / `a2`).
fn param_idents(params: &[ConcreteParam], cgctx: Option<&CodegenContext<'_>>) -> Vec<syn::Ident> {
    use syn::ext::IdentExt;
    let mut names = LocalScope::default();
    params
        .iter()
        .map(|p| {
            let ident = typemap::make_ident(&p.name).unraw().to_string();
            let ident = CodegenContext::param_name(cgctx, &ident);
            typemap::make_ident(&names.declare(&ident, Suffix::Param))
        })
        .collect()
}

/// The ident a dictionary helper's parameter binds. One named like the
/// helpers' `inner` local takes a trailing underscore, as does one named
/// like a static.
pub(crate) fn dictionary_param_ident(name: &str, cgctx: Option<&CodegenContext<'_>>) -> syn::Ident {
    let name = if name == "inner" { "inner_" } else { name };
    typemap::make_ident(&CodegenContext::param_name(cgctx, name))
}

/// The per-argument wasm-bindgen attribute for an extern parameter, or
/// empty tokens. Extern-only: plain Rust helpers can't carry custom
/// attributes on their parameters.
pub(crate) fn param_attr(
    p: &ConcreteParam,
    cgctx: Option<&CodegenContext<'_>>,
    scope: ScopeId,
) -> TokenStream {
    // The string-literal spelling rather than the bare ident: rustfmt
    // only normalises `name = <literal>` attribute arms, leaving
    // `slice = array` token-spaced verbatim.
    match typemap::param_slice_mode(p, cgctx, scope) {
        Some(typemap::SliceMode::View) => quote! { #[wasm_bindgen(slice = "view")] },
        Some(typemap::SliceMode::UnsharedView) => {
            let marker = super::UNSHARED_VIEW;
            quote! { #[wasm_bindgen(slice = #marker)] }
        }
        Some(typemap::SliceMode::Array) => quote! { #[wasm_bindgen(slice = "array")] },
        Some(typemap::SliceMode::Copy) => quote! { #[wasm_bindgen(slice = "copy")] },
        None => quote! {},
    }
}

/// A callable's own parameters, using argument-position `impl Trait`
/// bounds for strings and primitive unions in per-monomorphization mode
/// (see [`mono_argument_type`]), with generic hoisting (see
/// [`CodegenContext::hoisted_param_type`]): a parameter of a generic type
/// whose arguments include the top type takes a fresh type parameter in
/// each such position, declared after the callable's `bounds`. Only a
/// parameter's own type is hoisted, never one inside `Option` or another
/// wrapper, since a caller passing `None` would have nothing to infer the
/// parameter from.
pub(crate) fn generate_callable_params(
    params: &[ConcreteParam],
    cgctx: Option<&CodegenContext<'_>>,
    scope: ScopeId,
    from_module: &ts_gen_model::ir::ModuleContext,
    bounds: &mut Vec<TokenStream>,
) -> TokenStream {
    let Some(ctx) = cgctx else {
        return generate_concrete_params(params, cgctx, scope, from_module);
    };
    // Fresh names take the declaration's parameter names, numbered past
    // the callable's own parameters and any type the signature could name.
    let mut names = LocalScope::with_claimed(bounds.iter().filter_map(bound_name));
    let mut fresh = |name: &str| loop {
        let candidate = names.declare(name, Suffix::Pascal);
        let shadows = typemap::is_prelude_reserved(&candidate)
            || matches!(
                ctx.gctx.scopes.resolve_binding(scope, &candidate),
                Some(ts_gen_model::scope::Binding::Declared(_))
            );
        if !shadows {
            return candidate;
        }
    };
    // Under mono each position states the ABI bound it crosses at, and a
    // hoisted parameter only sits inside a handle's type arguments, which
    // need none, as the owning type's own parameters do.
    let bound = (!ctx.experimental_generic_mono).then(|| quote! { ::wasm_bindgen::JsGeneric });
    let items = params
        .iter()
        .zip(param_idents(params, cgctx))
        .map(|(param, name)| {
            let attr = param_attr(param, cgctx, scope);
            let hoisted = (!param.variadic)
                .then(|| ctx.hoisted_param_type(&param.type_ref, scope, from_module, &mut fresh))
                .flatten();
            let ty = match hoisted {
                Some((ty, hoisted)) => {
                    for h in hoisted {
                        let ident = typemap::make_ident(&h);
                        bounds.push(match &bound {
                            Some(bound) => quote! { #ident: #bound },
                            None => quote! { #ident },
                        });
                    }
                    ty
                }
                None => render_param_type(param, cgctx, scope, from_module),
            };
            quote! { #attr #name: #ty }
        })
        .collect::<Vec<_>>();
    quote! { #(#items),* }
}

/// The parameter a `<…>` entry (`T`, `T: Bound`) declares.
fn bound_name(bound: &TokenStream) -> Option<String> {
    match bound.clone().into_iter().next()? {
        proc_macro2::TokenTree::Ident(i) => Some(i.to_string()),
        _ => None,
    }
}

/// The Rust type of one concrete parameter, exactly as the emitters render
/// it. Cross-overload dedup compares these so two expansions collapse only
/// when their rendered signatures coincide.
pub(crate) fn render_param_type(
    param: &ConcreteParam,
    cgctx: Option<&CodegenContext<'_>>,
    scope: ScopeId,
    from_module: &ts_gen_model::ir::ModuleContext,
) -> TokenStream {
    let ty = render_shared_param_type(param, cgctx, scope, from_module);
    mut_view(param, ty, cgctx, scope)
}

/// A `{@slice mut view}` slice is `&mut [T]`: the callee writes through the
/// view, so a shared borrow would be written behind (IR.md §11).
fn mut_view(
    param: &ConcreteParam,
    ty: TokenStream,
    cgctx: Option<&CodegenContext<'_>>,
    scope: ScopeId,
) -> TokenStream {
    if param.slice_mode != Some(ts_gen_model::ir::SliceModeHint::View { mutable: true })
        || !matches!(
            typemap::param_slice_mode(param, cgctx, scope),
            Some(typemap::SliceMode::View | typemap::SliceMode::UnsharedView)
        )
    {
        return ty;
    }
    fn make_mut(t: &mut syn::Type) -> bool {
        match t {
            syn::Type::Reference(r) if matches!(*r.elem, syn::Type::Slice(_)) => {
                r.mutability = Some(Default::default());
                true
            }
            syn::Type::Path(p) => {
                p.path
                    .segments
                    .last_mut()
                    .is_some_and(|s| match &mut s.arguments {
                        syn::PathArguments::AngleBracketed(a) if s.ident == "Option" => {
                            a.args.iter_mut().any(|a| match a {
                                syn::GenericArgument::Type(t) => make_mut(t),
                                _ => false,
                            })
                        }
                        _ => false,
                    })
            }
            _ => false,
        }
    }
    let Ok(mut t) = syn::parse2::<syn::Type>(ty.clone()) else {
        return ty;
    };
    match make_mut(&mut t) {
        true => quote! { #t },
        false => ty,
    }
}

fn render_shared_param_type(
    param: &ConcreteParam,
    cgctx: Option<&CodegenContext<'_>>,
    scope: ScopeId,
    from_module: &ts_gen_model::ir::ModuleContext,
) -> TokenStream {
    let mono = cgctx.filter(|ctx| ctx.experimental_generic_mono);
    if param.variadic && !typemap::variadic_spreads_list(&param.type_ref, cgctx, scope) {
        return quote! { &[JsValue] };
    }
    if matches!(param.type_ref, TypeRef::Null) {
        return super::null_arms::marker();
    }
    if let Some(ty) =
        cgctx.and_then(|ctx| typemap::union_alias_argument(&param.type_ref, ctx, scope))
    {
        return ty;
    }
    mono.and_then(|ctx| {
        mono_argument_type(&param.type_ref).or_else(|| {
            typemap::mono_string_like_argument(&param.type_ref, ctx, scope, from_module)
        })
    })
    .unwrap_or_else(|| {
        typemap::to_syn_type(
            &param.type_ref,
            TypePosition::ARGUMENT,
            cgctx,
            scope,
            from_module,
        )
    })
}

/// Per-monomorphization argument bounds: a string becomes `impl
/// JsStringLike`, and a `buffer` `impl BufferSourceLike`. Each occurrence
/// is an independent anonymous type parameter, so inside a carrier a
/// string stays `&str`: a caller passing `None` would have nothing to
/// infer it from. A `buffer` keeps its bound there, since its handles
/// have no one borrowed form, and its `None` names a type
/// (`None::<&[u8]>`).
fn mono_argument_type(ty: &TypeRef) -> Option<TokenStream> {
    if let Some((core, n)) = ty.split_empties() {
        let inner = match &core {
            TypeRef::String | TypeRef::StringLiteral(_) => quote! { &str },
            core if is_buffer(core) => quote! { impl ::js_sys::BufferSourceLike },
            _ => return None,
        };
        return Some(typemap::nullable_carrier(inner, n, true));
    }
    match ty {
        TypeRef::String | TypeRef::StringLiteral(_) => {
            Some(quote! { impl ::wasm_bindgen::JsStringLike })
        }
        ty if is_buffer(ty) => Some(quote! { impl ::js_sys::BufferSourceLike }),
        TypeRef::Array(e) if is_buffer(e) => Some(quote! { &[impl ::js_sys::BufferSourceLike] }),
        _ => None,
    }
}

/// Rendered parameters for a dictionary factory, builder method, or setter.
pub struct DictionaryParams {
    /// One `Tn: ::js_sys::TypedArray` bound per `ArrayBufferView` param.
    pub bounds: Vec<TokenStream>,
    /// Extra `where` clause for Rust helper bodies. Extern declarations get
    /// theirs from [`state_abi_bounds`].
    pub helper_where_clause: TokenStream,
    /// The rendered `name: Type, …` list for Rust helper bodies.
    pub params: TokenStream,
    /// The same list for extern declarations, with per-argument
    /// wasm-bindgen attributes (`slice = ..`). Helpers must use
    /// [`Self::params`]: custom attributes don't parse on an ordinary
    /// `fn`'s parameters.
    pub extern_params: TokenStream,
}

/// Render dictionary factory params into a [`DictionaryParams`].
///
/// `ArrayBufferView` switches the helper into a generic signature
/// `<Tn: js_sys::TypedArray>` and a `&Tn` parameter, so callers can pass any
/// concrete typed-array (`Uint8Array`, `Int32Array`, etc.) without explicit
/// casts. All other types pass through `generate_concrete_params`.
///
/// Each synthesised ABV bound is a separate `TokenStream` (e.g.
/// `T: ::js_sys::TypedArray`). Callers compose the declarations with type-level generic bounds
/// (`T: ::wasm_bindgen::JsGeneric`) via [`render_generic_bounds`] so a single
/// `<...>` declaration carries every bound the `fn` needs.
///
/// Under per-monomorphization codegen, ordinary Rust helpers that call an
/// imported `&T` parameter repeat the import's reference ABI bound.
pub fn generate_dictionary_params(
    params: &[ConcreteParam],
    cgctx: Option<&CodegenContext<'_>>,
    scope: ScopeId,
    from_module: &ts_gen_model::ir::ModuleContext,
) -> DictionaryParams {
    generate_dictionary_params_in(
        params,
        &vec![scope; params.len()],
        cgctx,
        scope,
        from_module,
    )
}

/// [`generate_dictionary_params`] for params each resolving in its own
/// scope, as a dictionary's fields from different declarations do.
/// `scope` is the dictionary's body scope.
pub fn generate_dictionary_params_in(
    params: &[ConcreteParam],
    scopes: &[ScopeId],
    cgctx: Option<&CodegenContext<'_>>,
    scope: ScopeId,
    from_module: &ts_gen_model::ir::ModuleContext,
) -> DictionaryParams {
    let mut generic_idents: Vec<syn::Ident> = Vec::new();
    let mut extern_items: Vec<TokenStream> = Vec::new();
    // Skips names already bound in scope, such as the dictionary's own `<T>`.
    let mut letters = (0..)
        .map(generic_letter)
        .filter(|g| cgctx.is_none_or(|c| c.gctx.scopes.resolve_binding(scope, g).is_none()));
    let items: Vec<_> = params
        .iter()
        .zip(scopes)
        .map(|(p, &scope)| {
            let name = dictionary_param_ident(&p.name, cgctx);
            let ty = if !p.variadic && matches!(p.type_ref, TypeRef::ArrayBufferView) {
                let g = syn::Ident::new(
                    &letters.next().expect("unbounded"),
                    proc_macro2::Span::call_site(),
                );
                generic_idents.push(g.clone());
                quote! { &#g }
            } else {
                render_param_type(p, cgctx, scope, from_module)
            };
            let attr = param_attr(p, cgctx, scope);
            extern_items.push(quote! { #attr #name: #ty });
            quote! { #name: #ty }
        })
        .collect();

    let bounds = generic_idents
        .iter()
        .map(|g| quote! { #g: ::js_sys::TypedArray })
        .collect::<Vec<_>>();

    // This must mirror the import's reference ABI bound: the ordinary Rust
    // dictionary helper calls the import with `&T` directly.
    let helper_where_clause = if CodegenContext::generic_mono(cgctx) && !generic_idents.is_empty() {
        quote! {
            where
                #(#generic_idents: ::wasm_bindgen::convert::RefIntoWasmAbi),*
        }
    } else {
        quote! {}
    };

    DictionaryParams {
        bounds,
        helper_where_clause,
        params: quote! { #(#items),* },
        extern_params: quote! { #(#extern_items),* },
    }
}

/// Under per-monomorphization a type parameter crosses the ABI as itself,
/// so a generic import states the ABI traits it needs in a `where` clause:
/// `IntoWasmAbi` for an argument (`RefIntoWasmAbi` for a borrowed `&T` and
/// on the element of a borrowed `&[T]`),
/// `FromWasmAbi` for a return, and `'static` for an awaited one. An
/// imported type implements its ABI for any arguments, so it is bounded
/// only by `'static`; bare parameters and std containers of them are
/// bounded in full.
///
/// An erased import's type parameter is a `JsGeneric` handle, but an
/// awaited carrier of one (`Nullable<T>`) converts through the carrier's
/// ABI, so it is bounded by that carrier's trait.
///
/// `awaits_promise` is [`PromiseReturns::Promise`], under which a returned
/// `Promise<T>` converts `T` when awaited. Otherwise only an `async fn`
/// does, and a returned promise is a handle.
pub(crate) fn state_abi_bounds(items: &mut [syn::Item], awaits_promise: bool) {
    for item in items {
        match item {
            syn::Item::Mod(m) => {
                if let Some((_, items)) = &mut m.content {
                    state_abi_bounds(items, awaits_promise);
                }
            }
            syn::Item::ForeignMod(block) => {
                let mono = has_wasm_bindgen_flag(&block.attrs, "experimental_generic_mono");
                for item in &mut block.items {
                    match item {
                        syn::ForeignItem::Fn(f) if mono => state_fn_abi_bounds(f, awaits_promise),
                        syn::ForeignItem::Fn(f) => state_awaited_carrier_bound(f, awaits_promise),
                        _ => {}
                    }
                }
            }
            _ => {}
        }
    }
}

fn state_awaited_carrier_bound(f: &mut syn::ForeignItemFn, awaits_promise: bool) {
    let syn::ReturnType::Type(_, ret) = &f.sig.output else {
        return;
    };
    let ret = match f.sig.asyncness {
        Some(_) => result_ok_type(ret).unwrap_or(ret),
        None => match awaited_type(ret).filter(|_| awaits_promise) {
            Some(ret) => ret,
            None => return,
        },
    };
    let params: std::collections::HashSet<String> = f
        .sig
        .generics
        .type_params()
        .map(|p| p.ident.to_string())
        .collect();
    let Some((param, carrier)) = carrier_param(ret, &params) else {
        return;
    };
    let predicate: syn::WherePredicate = match carrier {
        "Option" => syn::parse_quote! { #ret: ::wasm_bindgen::convert::FromWasmAbi },
        _ => syn::parse_quote! { #param: ::wasm_bindgen::convert::NullableFromWasmAbi },
    };
    f.sig
        .generics
        .make_where_clause()
        .predicates
        .push(predicate);
}

fn has_wasm_bindgen_flag(attrs: &[syn::Attribute], flag: &str) -> bool {
    attrs.iter().any(|attr| match &attr.meta {
        syn::Meta::List(list) if list.path.is_ident("wasm_bindgen") => list
            .tokens
            .clone()
            .into_iter()
            .any(|t| matches!(t, proc_macro2::TokenTree::Ident(i) if i == flag)),
        _ => false,
    })
}

enum AbiShape {
    /// A type parameter or its associated type, or a std container or
    /// slice of one, whose ABI depends on the parameter.
    Dependent,
    /// An imported type, whose ABI does not.
    Imported,
    /// `impl Trait`, whose trait carries its ABI bound.
    Opaque,
}

fn abi_shape(ty: &syn::Type, params: &std::collections::HashSet<String>) -> AbiShape {
    match ty {
        syn::Type::Path(p) if p.qself.is_none() => {
            let last = p.path.segments.last().map(|s| s.ident.to_string());
            let bare = p.path.segments.len() == 1
                && matches!(p.path.segments[0].arguments, syn::PathArguments::None);
            // `U::Assoc`, an associated type of a parameter's trait.
            let projection = p.path.segments.len() == 2
                && params.contains(&p.path.segments[0].ident.to_string());
            match last.as_deref() {
                Some(name) if bare && params.contains(name) => AbiShape::Dependent,
                _ if projection => AbiShape::Dependent,
                Some("Option" | "Nullable" | "Vec" | "Box") => AbiShape::Dependent,
                _ => AbiShape::Imported,
            }
        }
        syn::Type::Paren(p) => abi_shape(&p.elem, params),
        syn::Type::Group(g) => abi_shape(&g.elem, params),
        syn::Type::ImplTrait(_) => AbiShape::Opaque,
        _ => AbiShape::Dependent,
    }
}

fn mentioned_params(
    tokens: TokenStream,
    params: &std::collections::HashSet<String>,
    out: &mut Vec<proc_macro2::Ident>,
) {
    for t in tokens {
        match t {
            proc_macro2::TokenTree::Ident(i) if params.contains(&i.to_string()) => {
                if !out.contains(&i) {
                    out.push(i);
                }
            }
            proc_macro2::TokenTree::Group(g) => mentioned_params(g.stream(), params, out),
            _ => {}
        }
    }
}

pub(crate) fn mentions_param(
    tokens: TokenStream,
    params: &std::collections::HashSet<String>,
) -> bool {
    tokens.into_iter().any(|t| match t {
        proc_macro2::TokenTree::Ident(i) => params.contains(&i.to_string()),
        proc_macro2::TokenTree::Group(g) => mentions_param(g.stream(), params),
        _ => false,
    })
}

fn state_fn_abi_bounds(f: &mut syn::ForeignItemFn, awaits_promise: bool) {
    use quote::ToTokens;
    let params: std::collections::HashSet<String> = f
        .sig
        .generics
        .type_params()
        .map(|p| p.ident.to_string())
        .collect();
    if params.is_empty() {
        return;
    }
    // Bounded type → its bounds, in first-seen order.
    let mut predicates: Vec<(TokenStream, Vec<TokenStream>)> = Vec::new();
    let mut bound = |ty: TokenStream, b: TokenStream| {
        let key = ty.to_string();
        match predicates.iter_mut().find(|(t, _)| t.to_string() == key) {
            Some((_, bounds)) => {
                if !bounds.iter().any(|x| x.to_string() == b.to_string()) {
                    bounds.push(b);
                }
            }
            None => predicates.push((ty, vec![b])),
        }
    };
    let into = quote! { ::wasm_bindgen::convert::IntoWasmAbi };
    let from = quote! { ::wasm_bindgen::convert::FromWasmAbi };
    // `Nullable<T>` (alone or under `Option`) has its ABI exactly when
    // `T: Nullable{Into,From}WasmAbi`, which is the form a generic caller
    // writes. `Option<T>` is bounded whole: the natives whose `Option` has
    // an ABI of its own (`f64`, `i64`) are not `Option{Into,From}WasmAbi`.
    let bounded = |ty: &syn::Type, abi: &TokenStream| -> (TokenStream, TokenStream) {
        if let Some((inner, "Nullable")) = carrier_param(ty, &params) {
            let abi = if abi.to_string().contains("Into") {
                quote! { ::wasm_bindgen::convert::NullableIntoWasmAbi }
            } else {
                quote! { ::wasm_bindgen::convert::NullableFromWasmAbi }
            };
            return (inner.to_token_stream(), abi);
        }
        (ty.to_token_stream(), abi.clone())
    };

    for input in &f.sig.inputs {
        let syn::FnArg::Typed(arg) = input else {
            continue;
        };
        if !mentions_param(arg.ty.to_token_stream(), &params) {
            continue;
        }
        match &*arg.ty {
            // wasm-bindgen marshals a borrowed type parameter through
            // `RefIntoWasmAbi` and a borrowed slice through its element's;
            // other referents through `&X` itself.
            syn::Type::Reference(r) => match &*r.elem {
                syn::Type::Path(p) if p.qself.is_none() && is_bare_param(&p.path, &params) => {
                    bound(
                        r.elem.to_token_stream(),
                        quote! { ::wasm_bindgen::convert::RefIntoWasmAbi },
                    );
                }
                syn::Type::Slice(slice) => {
                    let elem = &slice.elem;
                    bound(
                        quote! { #elem },
                        quote! { ::wasm_bindgen::convert::RefIntoWasmAbi },
                    );
                }
                elem => {
                    if let AbiShape::Dependent = abi_shape(elem, &params) {
                        bound(quote! { for<'__wbg> &'__wbg #elem }, into.clone());
                    }
                }
            },
            ty => {
                if let AbiShape::Dependent = abi_shape(ty, &params) {
                    let (ty, abi) = bounded(ty, &into);
                    bound(ty, abi);
                }
            }
        }
    }

    if let syn::ReturnType::Type(_, ret) = &f.sig.output {
        let awaited = match f.sig.asyncness {
            Some(_) => None,
            None => awaited_type(ret).filter(|_| awaits_promise),
        };
        let is_async = f.sig.asyncness.is_some() || awaited.is_some();
        let ret = match awaited {
            Some(ret) => ret,
            None if has_wasm_bindgen_flag(&f.attrs, "catch") => result_ok_type(ret).unwrap_or(ret),
            None => ret,
        };
        if mentions_param(ret.to_token_stream(), &params) {
            match abi_shape(ret, &params) {
                AbiShape::Dependent => {
                    let (ty, abi) = bounded(ret, &from);
                    bound(ty, abi);
                    if is_async {
                        let owner = match carrier_param(ret, &params) {
                            Some((inner, _)) => inner.to_token_stream(),
                            None => ret.to_token_stream(),
                        };
                        bound(owner, quote! { 'static });
                    }
                }
                AbiShape::Imported if is_async => {
                    let mut mentioned = Vec::new();
                    mentioned_params(ret.to_token_stream(), &params, &mut mentioned);
                    for p in mentioned {
                        bound(p.to_token_stream(), quote! { 'static });
                    }
                }
                _ => {}
            }
        }
    }

    if predicates.is_empty() {
        return;
    }
    let where_clause = f.sig.generics.make_where_clause();
    for (ty, bounds) in predicates {
        where_clause
            .predicates
            .push(syn::parse_quote! { #ty: #(#bounds)+* });
    }
}

fn is_bare_param(path: &syn::Path, params: &std::collections::HashSet<String>) -> bool {
    path.get_ident()
        .is_some_and(|i| params.contains(&i.to_string()))
}

/// The bare type parameter `T` of an `Option<T>`, `Nullable<T>` or
/// `Option<Nullable<T>>` (`Nullable<Option<T>>`), with the carrier whose ABI
/// trait bounds it.
fn carrier_param<'t>(
    ty: &'t syn::Type,
    params: &std::collections::HashSet<String>,
) -> Option<(&'t syn::Ident, &'static str)> {
    let syn::Type::Path(p) = ty else {
        return None;
    };
    let last = p.path.segments.last()?;
    let carrier = match last.ident.to_string().as_str() {
        "Option" => "Option",
        "Nullable" => "Nullable",
        _ => return None,
    };
    let syn::PathArguments::AngleBracketed(args) = &last.arguments else {
        return None;
    };
    let Some(syn::GenericArgument::Type(inner)) = args.args.first() else {
        return None;
    };
    match carrier_param(inner, params) {
        Some((param, "Nullable")) => return Some((param, "Nullable")),
        Some((param, "Option")) if carrier == "Nullable" => return Some((param, "Nullable")),
        _ => {}
    }
    let syn::Type::Path(inner) = inner else {
        return None;
    };
    inner
        .path
        .get_ident()
        .filter(|i| params.contains(&i.to_string()))
        .map(|i| (i, carrier))
}

/// `T` of a `Result<T, E>`.
fn result_ok_type(ty: &syn::Type) -> Option<&syn::Type> {
    first_arg_of(ty, "Result")
}

/// What a returned `Promise<T, E>` resolves to, which awaiting it converts
/// through `FromWasmAbi`.
fn awaited_type(ty: &syn::Type) -> Option<&syn::Type> {
    first_arg_of(ty, "Promise")
}

fn first_arg_of<'t>(ty: &'t syn::Type, head: &str) -> Option<&'t syn::Type> {
    let syn::Type::Path(p) = ty else {
        return None;
    };
    let last = p.path.segments.last()?;
    if last.ident != head {
        return None;
    }
    let syn::PathArguments::AngleBracketed(args) = &last.arguments else {
        return None;
    };
    match args.args.first()? {
        syn::GenericArgument::Type(ty) => Some(ty),
        _ => None,
    }
}

/// Wrap a list of `<T: Bound>` token streams into a `<T: Bound, U: Bound>`
/// declaration. Empty input renders as empty tokens (not `<>`), which is
/// what `quote!` interpolation expects for "no generics".
pub fn render_generic_bounds(bounds: &[TokenStream]) -> TokenStream {
    if bounds.is_empty() {
        quote! {}
    } else {
        quote! { <#(#bounds),*> }
    }
}

/// Generic identifier names, walking `T, U, V, W, X, Y, Z, A, B, C, ...`
/// and primed (`T2`, `U2`, ...) when more than 26 are needed.
fn generic_letter(index: usize) -> String {
    // T..Z then A..S — covers all 26 single-letter slots without repeats.
    const ORDER: &[u8] = b"TUVWXYZABCDEFGHIJKLMNOPQRS";
    let letter = ORDER[index % ORDER.len()] as char;
    let primes = index / ORDER.len();
    if primes == 0 {
        letter.to_string()
    } else {
        format!("{letter}{}", primes + 1)
    }
}

/// Returns true if the return type is void (no return value in Rust).
pub fn is_void_return(ty: &TypeRef) -> bool {
    matches!(ty, TypeRef::Void | TypeRef::Undefined)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::typemap::CodegenContext;
    use ts_gen_model::context::GlobalContext;
    use ts_gen_model::ir::{Nullability, TypeRef};

    fn no_used() -> LocalScope {
        LocalScope::default()
    }

    #[test]
    fn mono_externs_state_their_abi_bounds() {
        let mut file: syn::File = syn::parse_quote! {
            #[wasm_bindgen(experimental_generic_mono)]
            extern "C" {
                #[wasm_bindgen(method, catch)]
                pub async fn load<T, U>(this: &Store<T>, u: U, key: impl JsStringLike) -> Result<Holder<T>, JsValue>;
                pub fn find<T>(value: &T, rest: Vec<T>) -> Option<T>;
                pub fn plain(value: f64) -> f64;
                pub fn nullable<T, U>(value: Nullable<T>, both: Option<Nullable<U>>) -> Option<Nullable<T>>;
            }
        };
        state_abi_bounds(&mut file.items, false);
        let syn::Item::ForeignMod(block) = &file.items[0] else {
            unreachable!()
        };
        let wheres: Vec<String> = block
            .items
            .iter()
            .map(|item| match item {
                syn::ForeignItem::Fn(f) => f
                    .sig
                    .generics
                    .where_clause
                    .as_ref()
                    .map(|w| quote::ToTokens::to_token_stream(w).to_string())
                    .unwrap_or_default(),
                _ => unreachable!(),
            })
            .collect();
        assert_eq!(
            wheres,
            [
                "where U : :: wasm_bindgen :: convert :: IntoWasmAbi , T : 'static",
                "where T : :: wasm_bindgen :: convert :: RefIntoWasmAbi , \
                 Vec < T > : :: wasm_bindgen :: convert :: IntoWasmAbi , \
                 Option < T > : :: wasm_bindgen :: convert :: FromWasmAbi",
                "",
                "where T : :: wasm_bindgen :: convert :: NullableIntoWasmAbi + \
                 :: wasm_bindgen :: convert :: NullableFromWasmAbi , \
                 U : :: wasm_bindgen :: convert :: NullableIntoWasmAbi",
            ]
        );
    }

    #[test]
    fn mono_strings_use_anonymous_impl_trait() {
        assert_eq!(
            mono_argument_type(&TypeRef::String).unwrap().to_string(),
            "impl :: wasm_bindgen :: JsStringLike"
        );
        assert_eq!(
            mono_argument_type(&TypeRef::String.with_empties(Nullability::Undefined))
                .unwrap()
                .to_string(),
            "Option < & str >"
        );
        assert_eq!(
            mono_argument_type(&TypeRef::String.with_empties(Nullability::Null))
                .unwrap()
                .to_string(),
            "Nullable < & str >"
        );
        assert!(mono_argument_type(&TypeRef::Number).is_none());
    }

    #[test]
    fn param_idents_number_sanitised_collisions_without_underscores() {
        let params = ["a", "$a", "type", "type", "a2"].map(|n| concrete(n, TypeRef::Any, false));
        let idents: Vec<String> = param_idents(&params, None)
            .iter()
            .map(|i| i.to_string())
            .collect();
        assert_eq!(idents, ["a", "a2", "r#type", "type2", "a22"]);
    }

    fn string_param(name: &str) -> Param {
        Param {
            name: name.into(),
            js_name: None,
            type_ref: TypeRef::String,
            optional: false,
            variadic: false,
            slice_mode: None,
        }
    }

    fn concrete(name: &str, type_ref: TypeRef, variadic: bool) -> ConcreteParam {
        ConcreteParam {
            slice_mode: None,
            name: name.into(),
            type_ref,
            variadic,
        }
    }

    /// The bindings the IR states for `overloads`, one each and named
    /// apart, an optional parameter stating an overload without it too.
    fn stated(overloads: &[Overload<'_>]) -> Vec<ExpandedSignature> {
        let mut of = Vec::new();
        let mut given = Vec::new();
        for (i, o) in overloads.iter().enumerate() {
            for len in 0..=o.params.len() {
                if o.params[len..].first().is_some_and(|p| !p.optional) {
                    continue;
                }
                of.push(i);
                given.push(
                    o.params[..len]
                        .iter()
                        .map(|p| concrete(&p.name, p.type_ref.clone(), p.variadic))
                        .collect::<Vec<_>>(),
                );
            }
        }
        let of_first = of.iter().take_while(|&&i| i == 0).count();
        if let Some(primary) = primary_expansion(&given, of_first) {
            given[..=primary].rotate_right(1);
            of[..=primary].rotate_right(1);
        }
        let suffixes = compute_suffixes(&given);
        (of.into_iter().zip(given).zip(suffixes))
            .map(|((overload, params), name_suffix)| ExpandedSignature {
                overload,
                name_suffix,
                params,
                literal_arms: Vec::new(),
                fills: Vec::new(),
                made: Vec::new(),
            })
            .collect()
    }

    /// The signatures of `spec`'s overloads as [`stated`].
    fn build(
        spec: &CallableSpec<'_>,
        used: &mut LocalScope,
        cgctx: Option<&CodegenContext<'_>>,
    ) -> Vec<FunctionSignature> {
        build_signatures(spec, stated(spec.overloads), "", used, cgctx)
    }

    /// Build signatures for one overload with per-monomorphization on or off.
    fn expand_mode(
        mono: bool,
        js: &str,
        params: &[Param],
        ret: &TypeRef,
        used: &mut LocalScope,
    ) -> Vec<FunctionSignature> {
        let (gctx, scope) = test_ctx();
        let mut cgctx = CodegenContext::empty(&gctx, scope);
        cgctx.experimental_generic_mono = mono;
        build(
            &CallableSpec {
                js_name: js,
                rust_name: None,
                kind: SignatureKind::Function,
                module: &ModuleContext::Global,
                overloads: &[Overload {
                    params,
                    return_type: ret,
                    body_scope: scope,
                    throws: &Throws::None,
                    async_modifier: false,
                    doc: &None,
                }],
            },
            used,
            Some(&cgctx),
        )
    }

    #[test]
    fn mono_string_returns_add_js_string_variants() {
        let sigs = expand_mode(
            true,
            "value",
            &[string_param("fallback")],
            &TypeRef::String,
            &mut no_used(),
        );
        let names: Vec<(&str, bool)> = sigs
            .iter()
            .map(|s| (s.rust_name.as_str(), s.js_string_return))
            .collect();
        assert!(names.contains(&("value", false)));
        assert!(names.contains(&("value_js_string", true)));
        assert!(names.contains(&("try_value", false)));
        assert!(names.contains(&("try_value_js_string", true)));
        // The variant binds the same JS function with the same params.
        let js = sigs
            .iter()
            .find(|s| s.rust_name == "value_js_string")
            .unwrap();
        assert_eq!(js.js_name, "value");
        assert_eq!(js.params.len(), 1);
    }

    #[test]
    fn fallible_policy_promise_form_catches_sync_throws() {
        let promise = TypeRef::generic("Promise", vec![TypeRef::String]);
        let op = |throws: &Throws| {
            expand_fallible(
                "op",
                &[],
                &promise,
                SignatureKind::Method,
                throws,
                &mut no_used(),
            )
        };
        let sigs = op(&Throws::None);
        assert_eq!(sigs.len(), 2);
        assert_eq!(sigs[1].rust_name, "op_promise");
        assert!(!sigs[1].is_async() && sigs[1].catch);
        assert_eq!(sigs[1].return_type, promise);
        let typed = op(&Throws::Type(TypeRef::ident("TypeError")));
        assert_eq!(typed[1].error_type, Some(TypeRef::ident("TypeError")));
        let never = op(&Throws::Never);
        assert!(!never[1].catch && never[1].error_type.is_none());
    }

    /// `op(): Promise<string>` on a user module's class, under `mode`.
    fn promise_op(mode: PromiseReturns, fallible: bool, throws: &Throws) -> Vec<FunctionSignature> {
        let (gctx, scope) = test_ctx();
        let mut cgctx = CodegenContext::empty(&gctx, scope);
        cgctx.fallible = fallible;
        cgctx.promise_returns = mode;
        build(
            &CallableSpec {
                js_name: "op",
                rust_name: None,
                kind: SignatureKind::Method,
                module: &ModuleContext::Module("user-lib".into()),
                overloads: &[Overload {
                    params: &[],
                    return_type: &TypeRef::generic("Promise", vec![TypeRef::String]),
                    body_scope: scope,
                    throws,
                    async_modifier: false,
                    doc: &None,
                }],
            },
            &mut no_used(),
            Some(&cgctx),
        )
    }

    #[test]
    fn the_promise_form_rejects_with_what_the_async_fn_returns() {
        let type_error = Throws::Type(TypeRef::ident("TypeError"));
        for fallible in [false, true] {
            for throws in [&Throws::None, &type_error] {
                let sigs = promise_op(PromiseReturns::Both, fallible, throws);
                assert_eq!(sigs[0].form, PromiseForm::Async);
                assert_eq!(sigs[0].error_type.as_ref(), throws.as_type());
                assert_eq!(sigs[1].form, PromiseForm::Handle(throws.clone()));
            }
            let never = promise_op(PromiseReturns::Both, fallible, &Throws::Never);
            assert_eq!(never[1].form, PromiseForm::Handle(Throws::Never));
        }
    }

    #[test]
    fn promise_mode_binds_one_catching_promise_under_every_policy() {
        let promise = TypeRef::generic("Promise", vec![TypeRef::String]);
        let type_error = TypeRef::ident("TypeError");
        for fallible in [false, true] {
            let op = |throws: &Throws| promise_op(PromiseReturns::Promise, fallible, throws);
            let sigs = op(&Throws::None);
            assert_eq!(sigs.len(), 1);
            assert_eq!(sigs[0].rust_name, "op");
            assert!(sigs[0].catch);
            assert_eq!(sigs[0].form, PromiseForm::Value);
            assert_eq!(sigs[0].return_type, promise);
            let typed = op(&Throws::Type(type_error.clone()));
            assert_eq!(typed[0].error_type.as_ref(), Some(&type_error));
            let never = op(&Throws::Never);
            assert_eq!(never.len(), 1);
            assert!(!never[0].catch && never[0].error_type.is_none());
        }
    }

    #[test]
    fn async_mode_binds_the_async_fn_alone() {
        let type_error = TypeRef::ident("TypeError");
        for fallible in [false, true] {
            let op = |throws: &Throws| promise_op(PromiseReturns::Async, fallible, throws);
            let sigs = op(&Throws::None);
            assert_eq!(sigs.len(), 1);
            assert_eq!(sigs[0].rust_name, "op");
            assert!(sigs[0].is_async() && sigs[0].catch);
            assert_eq!(sigs[0].return_type, TypeRef::String);
            let typed = op(&Throws::Type(type_error.clone()));
            assert_eq!(typed[0].error_type.as_ref(), Some(&type_error));
            let never = op(&Throws::Never);
            assert_eq!(never.len(), 1);
            assert!(never[0].is_async() && !never[0].catch);
        }
    }

    #[test]
    fn promise_never_awaits_unit_in_every_mode() {
        let promise_never = TypeRef::generic("Promise", vec![TypeRef::Never]);
        let (gctx, scope) = test_ctx();
        let build = |mode| {
            let mut cgctx = CodegenContext::empty(&gctx, scope);
            cgctx.promise_returns = mode;
            build(
                &CallableSpec {
                    js_name: "rejectLater",
                    rust_name: None,
                    kind: SignatureKind::Function,
                    module: &ModuleContext::Global,
                    overloads: &[Overload {
                        params: &[],
                        return_type: &promise_never,
                        body_scope: scope,
                        throws: &Throws::Never,
                        async_modifier: false,
                        doc: &None,
                    }],
                },
                &mut no_used(),
                Some(&cgctx),
            )
        };
        // The promise itself, which `to_return_type` awaits as `()`.
        let sigs = build(PromiseReturns::Promise);
        assert_eq!(sigs.len(), 1);
        assert!(sigs[0].catch);
        assert_eq!(sigs[0].return_type, promise_never);
        let sigs = build(PromiseReturns::Async);
        assert_eq!(sigs.len(), 1);
        assert!(sigs[0].is_async() && sigs[0].catch);
        assert_eq!(sigs[0].return_type, TypeRef::Void);
    }

    #[test]
    fn builtin_global_and_async_promise_forms_never_catch() {
        let promise = TypeRef::generic("Promise", vec![TypeRef::String]);
        let type_error = Throws::Type(TypeRef::ident("TypeError"));
        let module = |m: &str| ModuleContext::Module(m.into());
        for (ctx, async_modifier) in [
            (ModuleContext::Global, false),
            (module("node:fs"), false),
            (module("fs"), false),
            (module("fs/promises"), false),
            (module("cloudflare:sockets"), false),
            (module("bun:sqlite"), false),
            (module("workerd:x"), false),
            (module("user-lib"), true),
        ] {
            for kind in [SignatureKind::Function, SignatureKind::Method] {
                for throws in [&Throws::None, &type_error] {
                    let sigs = expand_fallible_in(
                        &ctx,
                        async_modifier,
                        "op",
                        &[],
                        &promise,
                        kind,
                        throws,
                        &mut no_used(),
                    );
                    assert_eq!(sigs[1].rust_name, "op_promise");
                    assert!(!sigs[1].catch, "{ctx:?} {async_modifier}");
                    assert_eq!(sigs[1].error_type, None);
                    // `@throws` on an async callable types the rejection,
                    // which the `async fn` form keeps carrying.
                    assert!(sigs[0].is_async() && sigs[0].catch);
                    assert_eq!(sigs[0].error_type.as_ref(), throws.as_type());
                }
            }
        }
        // A module that only resembles a builtin is the user's: a package
        // registry's scheme, a URL, a `data:` or `blob:` URL, or a
        // lookalike name.
        for name in [
            "npm:lodash",
            "jsr:@std/path",
            "https://esm.sh/foo",
            "http://x",
            "file:///x",
            "data:text/javascript,export{}",
            "blob:https://x/uuid",
            "fsx",
            "node-fetch",
            "@cloudflare/workers-types",
        ] {
            let sigs = expand_fallible_in(
                &module(name),
                false,
                "op",
                &[],
                &promise,
                SignatureKind::Function,
                &Throws::None,
                &mut no_used(),
            );
            assert!(sigs[1].catch, "{name}");
        }
    }

    #[test]
    fn js_string_variants_need_mono_and_a_string_return() {
        let default = expand_mode(false, "value", &[], &TypeRef::String, &mut no_used());
        assert!(default.iter().all(|s| !s.js_string_return));
        let number = expand_mode(true, "count", &[], &TypeRef::Number, &mut no_used());
        assert!(number.iter().all(|s| !s.js_string_return));
    }

    #[test]
    fn js_string_variant_names_are_deduped() {
        let mut used = LocalScope::with_claimed(["value_js_string"]);
        let sigs = expand_mode(true, "value", &[], &TypeRef::String, &mut used);
        assert!(sigs.iter().any(|s| s.rust_name == "value_js_string_2"));
    }

    #[test]
    fn mono_bounds_params_switch_strings_only_in_mono_mode() {
        let (gctx, scope) = test_ctx();
        let mut cgctx = CodegenContext::empty(&gctx, scope);
        let params = [
            concrete("name", TypeRef::String, false),
            concrete("count", TypeRef::Number, false),
            concrete("rest", TypeRef::Any, true),
        ];
        let render = |cgctx: &CodegenContext<'_>| {
            generate_callable_params(
                &params,
                Some(cgctx),
                scope,
                &ts_gen_model::ir::ModuleContext::Global,
                &mut Vec::new(),
            )
            .to_string()
        };
        assert_eq!(
            render(&cgctx),
            "name : & str , count : f64 , rest : & [JsValue]"
        );
        cgctx.experimental_generic_mono = true;
        assert_eq!(
            render(&cgctx),
            "name : impl :: wasm_bindgen :: JsStringLike , count : f64 , rest : & [JsValue]"
        );
    }

    #[test]
    fn dictionary_params_helper_where_clause_only_in_mono_mode() {
        let (gctx, scope) = test_ctx();
        let mut cgctx = CodegenContext::empty(&gctx, scope);
        let params = [
            concrete("view", TypeRef::ArrayBufferView, false),
            concrete("label", TypeRef::String, false),
        ];
        let render = |cgctx: &CodegenContext<'_>| {
            generate_dictionary_params(
                &params,
                Some(cgctx),
                scope,
                &ts_gen_model::ir::ModuleContext::Global,
            )
        };

        let default = render(&cgctx);
        assert_eq!(default.bounds.len(), 1);
        assert_eq!(default.bounds[0].to_string(), "T : :: js_sys :: TypedArray");
        assert!(default.helper_where_clause.is_empty());
        assert_eq!(default.params.to_string(), "view : & T , label : & str");

        cgctx.experimental_generic_mono = true;
        let mono = render(&cgctx);
        assert_eq!(
            mono.helper_where_clause.to_string(),
            "where T : :: wasm_bindgen :: convert :: RefIntoWasmAbi"
        );
        assert_eq!(
            mono.params.to_string(),
            "view : & T , label : impl :: wasm_bindgen :: JsStringLike"
        );
    }

    #[test]
    fn dictionary_params_typed_array_generics_skip_names_in_scope() {
        let (mut gctx, root) = test_ctx();
        let scope = gctx.scopes.create_child(root);
        gctx.scopes.insert_type_param(scope, "T".to_string());
        gctx.scopes.insert_type_param(root, "V".to_string());
        let cgctx = CodegenContext::empty(&gctx, root);
        let params = [
            concrete("a", TypeRef::ArrayBufferView, false),
            concrete("b", TypeRef::ArrayBufferView, false),
        ];
        let rendered = generate_dictionary_params(
            &params,
            Some(&cgctx),
            scope,
            &ts_gen_model::ir::ModuleContext::Global,
        );
        assert_eq!(rendered.params.to_string(), "a : & U , b : & W");
    }

    /// Create a GlobalContext + scope + CodegenContext for tests.
    fn test_ctx() -> (GlobalContext, ScopeId) {
        let mut gctx = GlobalContext::new();
        let scope = gctx.create_root_scope();
        (gctx, scope)
    }

    /// Shorthand: build signatures for a single overload through the full
    /// per-callable pipeline (`build_signatures`).
    fn expand(
        js: &str,
        params: &[Param],
        ret: &TypeRef,
        kind: SignatureKind,
        doc: &Option<String>,
        used: &mut LocalScope,
    ) -> Vec<FunctionSignature> {
        expand_throws(js, params, ret, kind, &Throws::None, doc, used)
    }

    /// Like [`expand`] but with an explicit [`Throws`] state.
    fn expand_throws(
        js: &str,
        params: &[Param],
        ret: &TypeRef,
        kind: SignatureKind,
        throws: &Throws,
        doc: &Option<String>,
        used: &mut LocalScope,
    ) -> Vec<FunctionSignature> {
        let (gctx, scope) = test_ctx();
        let cgctx = CodegenContext::empty(&gctx, scope);
        build(
            &CallableSpec {
                js_name: js,
                rust_name: None,
                kind,
                module: &ModuleContext::Global,
                overloads: &[Overload {
                    params,
                    return_type: ret,
                    body_scope: scope,
                    throws,
                    async_modifier: false,
                    doc,
                }],
            },
            used,
            Some(&cgctx),
        )
    }

    /// Like [`expand_throws`] under `--fallible`.
    /// The callable is a user module's, whose calls can throw synchronously.
    fn expand_fallible(
        js: &str,
        params: &[Param],
        ret: &TypeRef,
        kind: SignatureKind,
        throws: &Throws,
        used: &mut LocalScope,
    ) -> Vec<FunctionSignature> {
        let user = ModuleContext::Module("user-lib".into());
        expand_fallible_in(&user, false, js, params, ret, kind, throws, used)
    }

    /// Like [`expand_fallible`], for a callable in `module`, declared
    /// `async` or not.
    #[allow(clippy::too_many_arguments)]
    fn expand_fallible_in(
        module: &ModuleContext,
        async_modifier: bool,
        js: &str,
        params: &[Param],
        ret: &TypeRef,
        kind: SignatureKind,
        throws: &Throws,
        used: &mut LocalScope,
    ) -> Vec<FunctionSignature> {
        let (gctx, scope) = test_ctx();
        let mut cgctx = CodegenContext::empty(&gctx, scope);
        cgctx.fallible = true;
        build(
            &CallableSpec {
                js_name: js,
                rust_name: None,
                kind,
                module,
                overloads: &[Overload {
                    params,
                    return_type: ret,
                    body_scope: scope,
                    throws,
                    async_modifier,
                    doc: &None,
                }],
            },
            used,
            Some(&cgctx),
        )
    }

    /// Shorthand: build signatures for multiple overloads.
    fn expand_overloads(
        js: &str,
        overloads: &[&[Param]],
        ret: &TypeRef,
        kind: SignatureKind,
        doc: &Option<String>,
        used: &mut LocalScope,
    ) -> Vec<FunctionSignature> {
        let (gctx, scope) = test_ctx();
        let cgctx = CodegenContext::empty(&gctx, scope);
        let overloads: Vec<Overload> = overloads
            .iter()
            .map(|&params| Overload {
                params,
                return_type: ret,
                body_scope: scope,
                throws: &Throws::None,
                async_modifier: false,
                doc,
            })
            .collect();
        build(
            &CallableSpec {
                js_name: js,
                rust_name: None,
                kind,
                overloads: &overloads,
                module: &ModuleContext::Global,
            },
            used,
            Some(&cgctx),
        )
    }

    fn param(name: &str) -> Param {
        Param {
            name: name.to_string(),
            js_name: None,
            type_ref: TypeRef::Any,
            optional: false,
            variadic: false,
            slice_mode: None,
        }
    }

    fn typed_param(name: &str, ty: TypeRef) -> Param {
        Param {
            name: name.to_string(),
            js_name: None,
            type_ref: ty,
            optional: false,
            variadic: false,
            slice_mode: None,
        }
    }

    fn opt_param(name: &str) -> Param {
        Param {
            name: name.to_string(),
            js_name: None,
            type_ref: TypeRef::Any,
            optional: true,
            variadic: false,
            slice_mode: None,
        }
    }

    fn opt_typed_param(name: &str, ty: TypeRef) -> Param {
        Param {
            name: name.to_string(),
            js_name: None,
            type_ref: ty,
            optional: true,
            variadic: false,
            slice_mode: None,
        }
    }

    fn variadic_param(name: &str) -> Param {
        Param {
            name: name.to_string(),
            js_name: None,
            type_ref: TypeRef::Any,
            optional: false,
            variadic: true,
            slice_mode: None,
        }
    }

    #[test]
    fn qualified_reference_suffix_uses_the_full_path() {
        let qualified = |path: &str| TypeRef::Reference {
            segments: path.split('.').map(String::from).collect(),
            generic_args: vec![],
        };
        assert_eq!(type_snake_name(&qualified("A.X")), "a_x");
        assert_eq!(
            type_snake_name(&qualified("NodeJS.TypedArray")),
            "node_js_typed_array"
        );
        assert_eq!(type_snake_name(&qualified("Array")), "slice");
    }

    #[test]
    fn public_rust_names_suffix_keywords() {
        assert_eq!(public_rust_name("type"), "type_");
        assert_eq!(public_rust_name("use"), "use_");
        assert_eq!(base_rust_name("type", SignatureKind::Setter), "set_type");
        assert_eq!(public_rust_name("type_with_null"), "type_with_null");

        let mut used = no_used();
        let sigs = expand(
            "do",
            &[param("name"), opt_param("config")],
            &TypeRef::Void,
            SignatureKind::Method,
            &None,
            &mut used,
        );
        let non_try: Vec<_> = sigs.iter().filter(|s| !s.catch).collect();
        assert_eq!(non_try[0].rust_name, "do_");
        assert_eq!(non_try[1].rust_name, "do_with_config");
    }

    #[test]
    fn test_no_optional_params() {
        let mut used = no_used();
        let sigs = expand(
            "foo",
            &[param("a"), param("b")],
            &TypeRef::Void,
            SignatureKind::Method,
            &None,
            &mut used,
        );
        // Should produce 2: foo (no catch) + try_foo (catch)
        assert_eq!(sigs.len(), 2);
        assert_eq!(sigs[0].rust_name, "foo");
        assert!(!sigs[0].catch);
        assert_eq!(sigs[0].params.len(), 2);
        assert_eq!(sigs[1].rust_name, "try_foo");
        assert!(sigs[1].catch);
    }

    #[test]
    fn test_constructor_no_try_variant() {
        let mut used = no_used();
        let sigs = expand(
            "Console",
            &[param("stdout")],
            &TypeRef::ident("Console"),
            SignatureKind::Constructor,
            &None,
            &mut used,
        );
        // Constructor: only 1 signature, catches by default, no try_ variant
        assert_eq!(sigs.len(), 1);
        assert_eq!(sigs[0].rust_name, "new");
        assert!(sigs[0].catch);
        assert!(!sigs[0].is_async());
    }

    #[test]
    fn test_promise_method_collapses_to_async() {
        // `foo(): Promise<string>` on a method should produce a single
        // `async fn foo() -> Result<string, JsValue>` signature — no `try_foo`
        // companion, since the async + catch form is already fallible.
        let mut used = no_used();
        let sigs = expand(
            "foo",
            &[],
            &TypeRef::generic("Promise", vec![TypeRef::String]),
            SignatureKind::Method,
            &None,
            &mut used,
        );
        assert_eq!(sigs.len(), 2, "async primary plus its `_promise` form");
        assert_eq!(sigs[0].rust_name, "foo");
        assert!(sigs[0].is_async(), "promise method must be async");
        assert!(sigs[0].catch, "async promise method must catch");
        // Return type is unwrapped from Promise<T> — wasm-bindgen rewraps as a
        // Promise on the JS side automatically when `async fn` is used.
        assert_eq!(sigs[0].return_type, TypeRef::String);
        // The sync form hands back the promise itself, un-unwrapped, and
        // does not catch under the default policy.
        assert_eq!(sigs[1].rust_name, "foo_promise");
        assert!(!sigs[1].is_async());
        assert!(!sigs[1].catch);
        assert_eq!(
            sigs[1].return_type,
            TypeRef::generic("Promise", vec![TypeRef::String])
        );
    }

    #[test]
    fn test_promise_function_collapses_to_async() {
        let mut used = no_used();
        let sigs = expand(
            "fetch",
            &[param("url")],
            &TypeRef::generic("Promise", vec![TypeRef::ident("Response")]),
            SignatureKind::Function,
            &None,
            &mut used,
        );
        assert_eq!(sigs.len(), 2);
        assert_eq!(sigs[0].rust_name, "fetch");
        assert!(sigs[0].is_async());
        assert!(sigs[0].catch);
        assert_eq!(sigs[0].return_type, TypeRef::ident("Response"));
        assert_eq!(sigs[1].rust_name, "fetch_promise");
    }

    #[test]
    fn test_promise_static_method_collapses_to_async() {
        let mut used = no_used();
        let sigs = expand(
            "all",
            &[param("promises")],
            &TypeRef::generic("Promise", vec![TypeRef::Any]),
            SignatureKind::StaticMethod,
            &None,
            &mut used,
        );
        assert_eq!(sigs.len(), 2);
        assert!(sigs[0].is_async());
        assert!(sigs[0].catch);
    }

    #[test]
    fn test_sync_method_keeps_try_pair() {
        // Regression guard — sync methods must still get the `name` + `try_name`
        // pair. The async collapse should only apply when the return type is
        // `Promise<T>`.
        let mut used = no_used();
        let sigs = expand(
            "compute",
            &[param("x")],
            &TypeRef::Number,
            SignatureKind::Method,
            &None,
            &mut used,
        );
        assert_eq!(sigs.len(), 2);
        assert_eq!(sigs[0].rust_name, "compute");
        assert!(!sigs[0].is_async());
        assert!(!sigs[0].catch);
        assert_eq!(sigs[1].rust_name, "try_compute");
        assert!(!sigs[1].is_async());
        assert!(sigs[1].catch);
    }

    #[test]
    fn test_promise_overloads_each_collapse() {
        // Two overloads, both promise-returning. Each surviving expanded
        // signature should be a standalone async fn — no `try_` siblings, even
        // when overload disambiguation produces multiple bindings.
        let mut used = no_used();
        let sigs = expand_overloads(
            "send",
            &[
                &[typed_param("message", TypeRef::ident("EmailMessage"))],
                &[typed_param("builder", TypeRef::Object)],
            ],
            &TypeRef::generic("Promise", vec![TypeRef::ident("EmailSendResult")]),
            SignatureKind::Method,
            &None,
            &mut used,
        );
        assert_eq!(
            sigs.len(),
            4,
            "two overloads → two async sigs + two `_promise`"
        );
        for sig in &sigs {
            assert!(
                !sig.rust_name.starts_with("try_"),
                "no try_ variant expected for promise overloads, got {}",
                sig.rust_name,
            );
        }
        for sig in sigs.iter().filter(|s| s.is_async()) {
            assert!(sig.catch, "{} should catch", sig.rust_name);
        }
        // Names should disambiguate via the standard `_with_<param>` suffix;
        // the promise form appends to the disambiguated name.
        assert_eq!(sigs[0].rust_name, "send");
        assert_eq!(sigs[1].rust_name, "send_promise");
        assert_eq!(sigs[2].rust_name, "send_with_builder");
        assert_eq!(sigs[3].rust_name, "send_with_builder_promise");
    }

    #[test]
    fn overloads_keep_their_own_return_type_and_scope() {
        let (mut gctx, outer) = test_ctx();
        let inner = gctx.create_child_scope(outer);
        let cgctx = CodegenContext::empty(&gctx, outer);
        let promise = TypeRef::generic("Promise", vec![TypeRef::String]);
        let by_string = [typed_param("x", TypeRef::String)];
        let by_number = [typed_param("x", TypeRef::Number)];
        let sigs = build(
            &CallableSpec {
                js_name: "f",
                rust_name: None,
                kind: SignatureKind::Function,
                module: &ModuleContext::Global,
                overloads: &[
                    Overload {
                        params: &by_string,
                        return_type: &promise,
                        body_scope: outer,
                        throws: &Throws::None,
                        async_modifier: false,
                        doc: &None,
                    },
                    Overload {
                        params: &by_number,
                        return_type: &TypeRef::Number,
                        body_scope: inner,
                        throws: &Throws::None,
                        async_modifier: false,
                        doc: &None,
                    },
                ],
            },
            &mut no_used(),
            Some(&cgctx),
        );
        let summary: Vec<_> = sigs
            .iter()
            .map(|s| {
                (
                    s.rust_name.as_str(),
                    s.is_async(),
                    &s.return_type,
                    s.body_scope,
                )
            })
            .collect();
        assert_eq!(
            summary,
            [
                ("f", true, &TypeRef::String, outer),
                ("f_promise", false, &promise, outer),
                ("f_with_f64", false, &TypeRef::Number, inner),
                ("try_f_with_f64", false, &TypeRef::Number, inner),
            ]
        );
    }

    #[test]
    fn test_promise_setter_does_not_become_async() {
        // Setters are never async — even if (somehow) the prop type was a
        // Promise, the setter signature itself is sync `set_x(val)`.
        let mut used = no_used();
        let sigs = expand(
            "value",
            &[typed_param(
                "val",
                TypeRef::generic("Promise", vec![TypeRef::String]),
            )],
            &TypeRef::Void,
            SignatureKind::Setter,
            &None,
            &mut used,
        );
        assert_eq!(sigs.len(), 1);
        assert_eq!(sigs[0].rust_name, "set_value");
        assert!(!sigs[0].is_async());
        // Setters never get `try_` either.
    }

    #[test]
    fn test_optional_expansion() {
        let mut used = no_used();
        let sigs = expand(
            "Console",
            &[
                param("stdout"),
                opt_param("stderr"),
                opt_param("ignoreErrors"),
            ],
            &TypeRef::ident("Console"),
            SignatureKind::Constructor,
            &None,
            &mut used,
        );
        // 3 constructor signatures (no try_ variants)
        assert_eq!(sigs.len(), 3);
        assert_eq!(sigs[0].rust_name, "new");
        assert_eq!(sigs[0].params.len(), 1);
        assert_eq!(sigs[1].rust_name, "new_with_stderr");
        assert_eq!(sigs[1].params.len(), 2);
        assert_eq!(sigs[2].rust_name, "new_with_stderr_and_ignore_errors");
        assert_eq!(sigs[2].params.len(), 3);
    }

    /// `(name, type)` of each param of the signature owning the bare `js`
    /// name, across `overloads` of one method.
    fn primary_params(js: &str, overloads: &[&[Param]]) -> Vec<(String, TypeRef)> {
        let sigs = expand_overloads(
            js,
            overloads,
            &TypeRef::Void,
            SignatureKind::Method,
            &None,
            &mut no_used(),
        );
        let primary = sigs.iter().find(|s| s.rust_name == js).unwrap();
        primary
            .params
            .iter()
            .map(|p| (p.name.clone(), p.type_ref.clone()))
            .collect()
    }

    fn named(params: &[(&str, TypeRef)]) -> Vec<(String, TypeRef)> {
        params
            .iter()
            .map(|(name, ty)| (name.to_string(), ty.clone()))
            .collect()
    }

    #[test]
    fn primary_is_shorter_prefix_of_required_options_overload() {
        let primary = primary_params(
            "get",
            &[
                &[
                    string_param("key"),
                    typed_param("options", TypeRef::ident("Conditional")),
                ],
                &[
                    string_param("key"),
                    opt_typed_param("options", TypeRef::ident("GetOptions")),
                ],
            ],
        );
        assert_eq!(primary, named(&[("key", TypeRef::String)]));
    }

    #[test]
    fn primary_is_later_zero_argument_overload() {
        let primary = primary_params("first", &[&[string_param("column")], &[]]);
        assert_eq!(primary, named(&[]));
    }

    #[test]
    fn primary_stays_with_first_overload_on_different_leading_names() {
        let primary = primary_params(
            "put",
            &[
                &[
                    string_param("key"),
                    string_param("value"),
                    opt_param("options"),
                ],
                &[param("entries"), opt_param("options")],
            ],
        );
        assert_eq!(
            primary,
            named(&[("key", TypeRef::String), ("value", TypeRef::String)])
        );
    }

    #[test]
    fn primary_stays_with_first_overload_on_different_leading_types() {
        let opts = TypeRef::ident("Options");
        let primary = primary_params(
            "find",
            &[
                &[string_param("key"), typed_param("opts", opts.clone())],
                &[typed_param("key", TypeRef::Number)],
            ],
        );
        assert_eq!(primary, named(&[("key", TypeRef::String), ("opts", opts)]));
    }

    #[test]
    fn test_optional_method_expansion() {
        let mut used = no_used();
        let sigs = expand(
            "count",
            &[opt_param("label")],
            &TypeRef::Void,
            SignatureKind::Method,
            &None,
            &mut used,
        );
        // 2 expansions × 2 (normal + try_) = 4
        assert_eq!(sigs.len(), 4);
        assert_eq!(sigs[0].rust_name, "count");
        assert_eq!(sigs[0].params.len(), 0);
        assert!(!sigs[0].catch);
        assert_eq!(sigs[1].rust_name, "try_count");
        assert!(sigs[1].catch);
        assert_eq!(sigs[2].rust_name, "count_with_label");
        assert_eq!(sigs[2].params.len(), 1);
        assert_eq!(sigs[3].rust_name, "try_count_with_label");
    }

    #[test]
    fn test_variadic_param() {
        let mut used = no_used();
        let sigs = expand(
            "log",
            &[variadic_param("data")],
            &TypeRef::Void,
            SignatureKind::Method,
            &None,
            &mut used,
        );
        // Variadic is always present — 1 signature × 2 (normal + try_) = 2
        assert_eq!(sigs.len(), 2);
        assert_eq!(sigs[0].rust_name, "log");
        assert_eq!(sigs[0].params.len(), 1);
        assert!(sigs[0].params[0].variadic);
        assert_eq!(sigs[1].rust_name, "try_log");
    }

    #[test]
    fn test_doc_on_all_variants() {
        let doc = Some("Hello".to_string());
        let mut used = no_used();
        let sigs = expand(
            "count",
            &[opt_param("label")],
            &TypeRef::Void,
            SignatureKind::Method,
            &doc,
            &mut used,
        );
        assert_eq!(sigs[0].doc, Some("Hello".to_string()));
        assert_eq!(sigs[1].doc, Some("Hello".to_string())); // try_count
        assert_eq!(sigs[2].doc, Some("Hello".to_string())); // count_with_label
        assert_eq!(sigs[3].doc, Some("Hello".to_string())); // try_count_with_label
    }

    #[test]
    fn test_throws_never_suppresses_try_variant() {
        // `@throws {never}` on a sync method: only the primary signature is
        // emitted — no `try_count` companion. The primary stays non-catching.
        let mut used = no_used();
        let sigs = expand_throws(
            "count",
            &[],
            &TypeRef::Void,
            SignatureKind::Method,
            &Throws::Never,
            &None,
            &mut used,
        );
        assert_eq!(sigs.len(), 1, "nothrow methods get no try_ companion");
        assert_eq!(sigs[0].rust_name, "count");
        assert!(!sigs[0].catch);
        assert!(!sigs[0].is_async());
    }

    #[test]
    fn test_throws_never_suppresses_try_for_function() {
        let mut used = no_used();
        let sigs = expand_throws(
            "id",
            &[param("x")],
            &TypeRef::Any,
            SignatureKind::Function,
            &Throws::Never,
            &None,
            &mut used,
        );
        assert_eq!(sigs.len(), 1);
        assert_eq!(sigs[0].rust_name, "id");
        assert!(!sigs[0].catch);
    }

    #[test]
    fn test_throws_never_async_drops_catch() {
        // `@throws {never}` on a Promise-returning method: emit
        // `async fn -> T` (no `Result`, no `catch`).
        let mut used = no_used();
        let sigs = expand_throws(
            "loaded",
            &[],
            &TypeRef::generic("Promise", vec![TypeRef::String]),
            SignatureKind::Method,
            &Throws::Never,
            &None,
            &mut used,
        );
        assert_eq!(sigs.len(), 2);
        assert_eq!(sigs[0].rust_name, "loaded");
        assert!(sigs[0].is_async());
        assert!(
            !sigs[0].catch,
            "nothrow async drops catch — return type is T directly"
        );
        assert!(sigs[0].error_type.is_none());
        assert_eq!(sigs[0].return_type, TypeRef::String);
        assert_eq!(sigs[1].rust_name, "loaded_promise");
        assert!(!sigs[1].catch);
    }

    #[test]
    fn test_throws_never_optional_method_no_try_pairs() {
        // Optional params still expand the parameter axis, but each
        // expansion has no `try_` sibling.
        let mut used = no_used();
        let sigs = expand_throws(
            "count",
            &[opt_param("label")],
            &TypeRef::Void,
            SignatureKind::Method,
            &Throws::Never,
            &None,
            &mut used,
        );
        // Two expansions × 1 (no try_) = 2
        assert_eq!(sigs.len(), 2);
        assert_eq!(sigs[0].rust_name, "count");
        assert_eq!(sigs[1].rust_name, "count_with_label");
        assert!(sigs.iter().all(|s| !s.catch));
        assert!(sigs.iter().all(|s| !s.rust_name.starts_with("try_")));
    }

    #[test]
    fn test_throws_never_constructor_is_plain() {
        let mut used = no_used();
        let sigs = expand_throws(
            "Foo",
            &[param("x")],
            &TypeRef::ident("Foo"),
            SignatureKind::Constructor,
            &Throws::Never,
            &None,
            &mut used,
        );
        assert_eq!(sigs.len(), 1);
        assert_eq!(sigs[0].rust_name, "new");
        assert!(!sigs[0].catch);
        assert!(sigs[0].error_type.is_none());
        assert!(!sigs[0].is_async());
    }

    #[test]
    fn test_throws_typed_keeps_try_pair() {
        // Typed `Throws::Type(...)` behaves like the existing `@throws {T}`
        // — sync still gets the `try_` companion, with the typed error.
        let err = TypeRef::ident("ImagesError");
        let mut used = no_used();
        let sigs = expand_throws(
            "upload",
            &[param("file")],
            &TypeRef::Void,
            SignatureKind::Method,
            &Throws::Type(err.clone()),
            &None,
            &mut used,
        );
        assert_eq!(sigs.len(), 2);
        assert_eq!(sigs[0].rust_name, "upload");
        assert!(!sigs[0].catch);
        assert_eq!(sigs[1].rust_name, "try_upload");
        assert!(sigs[1].catch);
        assert_eq!(sigs[1].error_type.as_ref(), Some(&err));
    }

    #[test]
    fn test_fallible_sync_method_is_single_result_form() {
        // Under `--fallible` the primary itself catches; no `try_` sibling.
        let mut used = no_used();
        let sigs = expand_fallible(
            "compute",
            &[param("x")],
            &TypeRef::Number,
            SignatureKind::Method,
            &Throws::None,
            &mut used,
        );
        assert_eq!(sigs.len(), 1);
        assert_eq!(sigs[0].rust_name, "compute");
        assert!(sigs[0].catch);
        assert!(!sigs[0].is_async());
        assert!(sigs[0].error_type.is_none(), "untyped error defaults later");
    }

    #[test]
    fn test_fallible_optional_params_expand_without_try() {
        let mut used = no_used();
        let sigs = expand_fallible(
            "count",
            &[opt_param("label")],
            &TypeRef::Void,
            SignatureKind::Function,
            &Throws::None,
            &mut used,
        );
        assert_eq!(sigs.len(), 2);
        assert_eq!(sigs[0].rust_name, "count");
        assert_eq!(sigs[1].rust_name, "count_with_label");
        assert!(sigs.iter().all(|s| s.catch));
    }

    #[test]
    fn test_fallible_throws_never_stays_infallible() {
        let mut used = no_used();
        let sigs = expand_fallible(
            "count",
            &[],
            &TypeRef::Void,
            SignatureKind::Method,
            &Throws::Never,
            &mut used,
        );
        assert_eq!(sigs.len(), 1);
        assert_eq!(sigs[0].rust_name, "count");
        assert!(!sigs[0].catch);
    }

    #[test]
    fn test_fallible_typed_throws_on_primary() {
        let err = TypeRef::ident("RangeError");
        let mut used = no_used();
        let sigs = expand_fallible(
            "upload",
            &[param("file")],
            &TypeRef::Void,
            SignatureKind::Method,
            &Throws::Type(err.clone()),
            &mut used,
        );
        assert_eq!(sigs.len(), 1);
        assert_eq!(sigs[0].rust_name, "upload");
        assert!(sigs[0].catch);
        assert_eq!(sigs[0].error_type.as_ref(), Some(&err));
    }

    #[test]
    fn test_fallible_leaves_async_constructor_setter_unchanged() {
        let cases: [(&str, &[Param], TypeRef, SignatureKind); 3] = [
            (
                "load",
                &[],
                TypeRef::generic("Promise", vec![TypeRef::String]),
                SignatureKind::Method,
            ),
            (
                "Foo",
                &[param("x")],
                TypeRef::ident("Foo"),
                SignatureKind::Constructor,
            ),
            ("value", &[param("v")], TypeRef::Void, SignatureKind::Setter),
        ];
        for (js, params, ret, kind) in cases {
            let plain = expand_throws(js, params, &ret, kind, &Throws::None, &None, &mut no_used());
            let fallible = expand_fallible(js, params, &ret, kind, &Throws::None, &mut no_used());
            assert_eq!(plain.len(), fallible.len(), "{js}");
            // An async callable's `_promise` form is a sync callable and
            // follows the policy (see
            // `fallible_policy_promise_form_catches_sync_throws`).
            let pairs = plain.iter().zip(&fallible);
            for (a, b) in pairs.filter(|(a, _)| !a.rust_name.ends_with("_promise")) {
                assert_eq!(a.rust_name, b.rust_name, "{js}");
                assert_eq!(a.catch, b.catch, "{js}");
                assert_eq!(a.is_async(), b.is_async(), "{js}");
                assert_eq!(a.error_type, b.error_type, "{js}");
            }
        }
    }

    #[test]
    fn never_return_keeps_only_the_catching_form() {
        // Default: one form, which catches under the bare name and returns
        // `()`; there is no twin for `try_` to tell it apart from.
        for kind in [
            SignatureKind::Method,
            SignatureKind::StaticMethod,
            SignatureKind::Function,
        ] {
            let mut used = no_used();
            let sigs = expand_throws(
                "valueOf",
                &[],
                &TypeRef::Never,
                kind,
                &Throws::None,
                &None,
                &mut used,
            );
            assert_eq!(sigs.len(), 1, "{kind:?}");
            assert_eq!(sigs[0].rust_name, "value_of");
            assert!(sigs[0].catch && !sigs[0].is_async());
            assert_eq!(sigs[0].return_type, TypeRef::Void);
            // No `try_` name is claimed.
            assert_eq!(used.declare("try_value_of", Suffix::Snake), "try_value_of");
        }
        // `--fallible`: the same.
        let sigs = expand_fallible(
            "valueOf",
            &[],
            &TypeRef::Never,
            SignatureKind::Method,
            &Throws::None,
            &mut no_used(),
        );
        assert_eq!(sigs.len(), 1);
        assert_eq!(sigs[0].rust_name, "value_of");
        assert!(sigs[0].catch);
        assert_eq!(sigs[0].return_type, TypeRef::Void);
    }

    #[test]
    fn never_return_keeps_typed_error_and_overrides_throws_never() {
        let range = TypeRef::ident("RangeError");
        let typed = expand_throws(
            "fail",
            &[],
            &TypeRef::Never,
            SignatureKind::Function,
            &Throws::Type(range.clone()),
            &None,
            &mut no_used(),
        );
        assert_eq!(typed.len(), 1);
        assert_eq!(typed[0].error_type, Some(range));
        for sigs in [
            expand_throws(
                "fail",
                &[],
                &TypeRef::Never,
                SignatureKind::Function,
                &Throws::Never,
                &None,
                &mut no_used(),
            ),
            expand_fallible(
                "fail",
                &[],
                &TypeRef::Never,
                SignatureKind::Function,
                &Throws::Never,
                &mut no_used(),
            ),
        ] {
            assert_eq!(sigs.len(), 1);
            assert!(sigs[0].catch);
            assert_eq!(sigs[0].error_type, None);
            assert_eq!(sigs[0].return_type, TypeRef::Void);
        }
    }

    #[test]
    fn promise_never_awaits_unit() {
        let promise_never = TypeRef::generic("Promise", vec![TypeRef::Never]);
        for throws in [Throws::None, Throws::Never] {
            let sigs = expand_throws(
                "rejectLater",
                &[],
                &promise_never,
                SignatureKind::Function,
                &throws,
                &None,
                &mut no_used(),
            );
            assert_eq!(sigs.len(), 2, "{throws:?}");
            assert_eq!(sigs[0].rust_name, "reject_later");
            assert!(sigs[0].is_async() && sigs[0].catch, "{throws:?}");
            assert_eq!(sigs[0].return_type, TypeRef::Void);
            assert_eq!(sigs[1].rust_name, "reject_later_promise");
            assert!(!sigs[1].is_async());
            assert_eq!(
                sigs[1].return_type,
                TypeRef::generic("Promise", vec![TypeRef::Void])
            );
        }
    }

    #[test]
    fn never_return_applies_per_overload() {
        let (gctx, scope) = test_ctx();
        let cgctx = CodegenContext::empty(&gctx, scope);
        let s = [typed_param("value", TypeRef::String)];
        let n = [typed_param("value", TypeRef::Number)];
        let overload = |params, return_type| Overload {
            params,
            return_type,
            body_scope: scope,
            throws: &Throws::None,
            async_modifier: false,
            doc: &None,
        };
        let sigs = build(
            &CallableSpec {
                js_name: "check",
                rust_name: None,
                kind: SignatureKind::Function,
                module: &ModuleContext::Global,
                overloads: &[
                    overload(&s, &TypeRef::String),
                    overload(&n, &TypeRef::Never),
                ],
            },
            &mut no_used(),
            Some(&cgctx),
        );
        let names: Vec<_> = sigs.iter().map(|s| s.rust_name.as_str()).collect();
        assert_eq!(names, ["check", "try_check", "check_with_f64"]);
        assert!(sigs[2].catch);
        assert_eq!(sigs[2].return_type, TypeRef::Void);
    }

    #[test]
    fn never_return_leaves_constructors_alone() {
        let sigs = expand_throws(
            "Foo",
            &[],
            &TypeRef::Never,
            SignatureKind::Constructor,
            &Throws::None,
            &None,
            &mut no_used(),
        );
        assert_eq!(sigs.len(), 1);
        assert_eq!(sigs[0].rust_name, "new");
        assert_eq!(sigs[0].return_type, TypeRef::Never);
    }

    #[test]
    fn test_throws_typed_async_carries_error_type() {
        let err = TypeRef::ident("ImagesError");
        let mut used = no_used();
        let sigs = expand_throws(
            "upload",
            &[],
            &TypeRef::generic("Promise", vec![TypeRef::String]),
            SignatureKind::Method,
            &Throws::Type(err.clone()),
            &None,
            &mut used,
        );
        assert_eq!(sigs.len(), 2);
        assert!(sigs[0].is_async());
        assert!(sigs[0].catch);
        assert_eq!(sigs[0].error_type.as_ref(), Some(&err));
        // Default policy: the sync promise form does not catch, so the
        // typed error does not apply to it.
        assert_eq!(sigs[1].rust_name, "upload_promise");
        assert!(!sigs[1].catch);
        assert!(sigs[1].error_type.is_none());
    }

    #[test]
    fn test_try_collision_deduped() {
        // If "try_count" is already taken, the try_ variant gets a numeric suffix.
        let mut used = LocalScope::with_claimed(["try_count"]);
        let sigs = expand(
            "count",
            &[param("x")],
            &TypeRef::Void,
            SignatureKind::Method,
            &None,
            &mut used,
        );
        assert_eq!(sigs.len(), 2);
        assert_eq!(sigs[0].rust_name, "count");
        assert!(!sigs[0].catch);
        assert_eq!(sigs[1].rust_name, "try_count_2");
        assert!(sigs[1].catch);
    }

    #[test]
    fn test_name_collision_deduped() {
        // Two separate expand calls with the same JS name — second gets numeric suffix.
        let mut used = no_used();
        let sigs1 = expand(
            "foo",
            &[param("a")],
            &TypeRef::Void,
            SignatureKind::Method,
            &None,
            &mut used,
        );
        let sigs2 = expand(
            "foo",
            &[param("a"), param("b")],
            &TypeRef::Void,
            SignatureKind::Method,
            &None,
            &mut used,
        );
        assert_eq!(sigs1[0].rust_name, "foo");
        assert_eq!(sigs2[0].rust_name, "foo_2");
    }

    fn names(js: &str, overloads: &[&[Param]]) -> Vec<String> {
        let mut used = no_used();
        expand_overloads(
            js,
            overloads,
            &TypeRef::Void,
            SignatureKind::Function,
            &None,
            &mut used,
        )
        .into_iter()
        .filter(|s| !s.catch)
        .map(|s| s.rust_name)
        .collect()
    }

    #[test]
    fn overload_variants_are_named_for_what_they_add() {
        // Across overloads the variant that only adds `options` is named
        // for it; the other overload keeps its parameter name.
        let put = [
            typed_param("key", TypeRef::String),
            typed_param("value", TypeRef::String),
            opt_typed_param("options", TypeRef::ident("PutOptions")),
        ];
        let entries = [
            typed_param("entries", TypeRef::ident("Entries")),
            opt_typed_param("options", TypeRef::ident("PutOptions")),
        ];
        assert_eq!(
            names("put", &[&put, &entries]),
            [
                "put",
                "put_with_options",
                "put_with_entries",
                "put_with_entries_and_options"
            ]
        );
    }

    #[test]
    fn a_with_base_continues_with_and() {
        let with = [
            typed_param("fields", TypeRef::ident("Fields")),
            opt_typed_param("options", TypeRef::ident("Options")),
        ];
        assert_eq!(names("with", &[&with]), ["with", "with_and_options"]);
        assert_eq!(join_suffix("set_with", "_with_str"), "set_with_and_str");
        assert_eq!(join_suffix("without", "_with_str"), "without_with_str");
        assert_eq!(join_suffix("with", "_2"), "with_2");
    }

    #[test]
    fn test_overloads_with_different_types() {
        // foo(x: string) and foo(x: Promise<string>) should expand as
        // foo and foo_with_promise.
        let mut used = no_used();
        let overload1 = [typed_param("x", TypeRef::String)];
        let overload2 = [typed_param(
            "x",
            TypeRef::generic("Promise", vec![TypeRef::String]),
        )];
        let sigs = expand_overloads(
            "foo",
            &[&overload1, &overload2],
            &TypeRef::Void,
            SignatureKind::Method,
            &None,
            &mut used,
        );

        let non_try: Vec<_> = sigs.iter().filter(|s| !s.catch).collect();
        assert_eq!(non_try.len(), 2);
        assert_eq!(non_try[0].rust_name, "foo");
        assert_eq!(non_try[1].rust_name, "foo_with_promise");
    }

    // Generic containers are opaque to signature flattening.

    fn flatten_no_ctx(ty: &TypeRef) -> Vec<TypeRef> {
        let (gctx, scope) = test_ctx();
        let cgctx = CodegenContext::empty(&gctx, scope);
        union_alias_alternatives(ty, &cgctx, scope).unwrap()
    }

    #[test]
    fn alias_alternatives_fan_out_only_where_they_read_alike() {
        let src = r#"
            interface Inner { top: string; }
            type InnerOrName = Inner | string;
            type Names = string | number;
            declare namespace Shadow {
                interface Inner { shadow: boolean; }
            }
        "#;
        let (module, gctx) = ts_gen::parse_source(src, None).unwrap();
        let cgctx = CodegenContext::from_module(&module, &gctx);
        let file = module.file_scopes[0];
        let shadow = gctx.scopes.resolve_namespace(file, "Shadow").unwrap();
        // Fanning out through every alias, as a union alias's own arms do.
        let flat = |name: &str, scope| {
            union_alias_alternatives(&TypeRef::ident(name), &cgctx, scope).unwrap()
        };
        assert_eq!(
            flat("InnerOrName", file),
            vec![TypeRef::ident("Inner"), TypeRef::String]
        );
        assert_eq!(
            flat("Names", shadow),
            vec![TypeRef::String, TypeRef::Number]
        );
        // `Shadow` reads `Inner` as its own, so the alias stays whole.
        assert_eq!(
            flat("InnerOrName", shadow),
            vec![TypeRef::ident("InnerOrName")]
        );
    }

    #[test]
    fn record_with_mixed_primitive_union_does_not_distribute() {
        let union_v = TypeRef::union([TypeRef::String, TypeRef::Number, TypeRef::Boolean]);
        let ty = TypeRef::generic("Record", vec![TypeRef::String, union_v.clone()]);
        let alts = flatten_no_ctx(&ty);
        assert_eq!(alts.len(), 1);
        match alts[0].as_generic_head("Record") {
            Some([_, v]) => assert_eq!(*v, union_v),
            other => panic!("expected Record, got {other:?}"),
        }
    }

    #[test]
    fn record_with_union_key_does_not_distribute() {
        let union_k = TypeRef::union([TypeRef::String, TypeRef::Number]);
        let ty = TypeRef::generic("Record", vec![union_k.clone(), TypeRef::String]);
        let alts = flatten_no_ctx(&ty);
        assert_eq!(alts.len(), 1);
        match alts[0].as_generic_head("Record") {
            Some([k, _]) => assert_eq!(*k, union_k),
            other => panic!("expected Record, got {other:?}"),
        }
    }

    #[test]
    fn record_with_single_typed_value_keeps_typed_phantom() {
        let ty = TypeRef::generic("Record", vec![TypeRef::String, TypeRef::String]);
        let alts = flatten_no_ctx(&ty);
        assert_eq!(alts.len(), 1);
        match alts[0].as_generic_head("Record") {
            Some([_, v]) => assert_eq!(*v, TypeRef::String),
            other => panic!("expected Record, got {other:?}"),
        }
    }

    #[test]
    fn array_with_mixed_primitive_union_does_not_distribute() {
        let union_v = TypeRef::union([TypeRef::String, TypeRef::Number]);
        let ty = TypeRef::Array(Box::new(union_v.clone()));
        let alts = flatten_no_ctx(&ty);
        assert_eq!(alts.len(), 1);
        match &alts[0] {
            TypeRef::Array(inner) => assert_eq!(**inner, union_v),
            other => panic!("expected Array, got {other:?}"),
        }
    }

    #[test]
    fn map_with_union_type_args_does_not_distribute() {
        let k = TypeRef::union([TypeRef::String, TypeRef::Number]);
        let v = TypeRef::union([TypeRef::String, TypeRef::Boolean]);
        let ty = TypeRef::generic("Map", vec![k.clone(), v.clone()]);
        let alts = flatten_no_ctx(&ty);
        assert_eq!(alts.len(), 1);
        match alts[0].as_generic_head("Map") {
            Some([map_k, map_v]) => {
                assert_eq!(*map_k, k);
                assert_eq!(*map_v, v);
            }
            other => panic!("expected Map, got {other:?}"),
        }
    }

    #[test]
    fn promise_with_union_does_not_distribute() {
        let union_v = TypeRef::union([TypeRef::String, TypeRef::Number]);
        let ty = TypeRef::generic("Promise", vec![union_v.clone()]);
        let alts = flatten_no_ctx(&ty);
        assert_eq!(alts.len(), 1);
        match alts[0].as_promise_inner() {
            Some(inner) => assert_eq!(*inner, union_v),
            None => panic!("expected Promise, got {:?}", alts[0]),
        }
    }
}
