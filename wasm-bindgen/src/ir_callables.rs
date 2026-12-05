//! Callables bound from their IR overloads.
//!
//! One IR overload is one binding, or one per arm of each `union`
//! parameter it takes. They are named apart by the Rust `_with_`
//! vocabulary, and by the string constants their calls pass. A callable
//! the signature model can't state is left unbound, with a warning.

use crate::signatures::{
    build_signatures, compute_suffixes, compute_suffixes_in, param_attr, primary_expansion,
    render_param_type, CallableSpec, ConcreteParam, ExpandedSignature, FunctionSignature,
    LiteralArm, Overload, SignatureKind, CARTESIAN_PRODUCT_LIMIT,
};
use crate::type_params::Reading;
use crate::typemap::CodegenContext;
use ts_gen_model::ir::{ModuleContext, TypeParam, TypeRef};
use ts_gen_model::scope::ScopeId;
use ts_gen_model::util::naming::{literal_snake, to_snake_case, LocalScope};

/// Which members of a container are the callable's overloads.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Form {
    Function,
    /// A top-level getter.
    Variable,
    Method,
    Static,
    Constructor,
    /// A constructor `new`ing the JS value at the path `js_name` names
    /// (`@js(new = Wrap)`), on the type it returns.
    Value,
    Get,
    StaticGet,
    Set,
    StaticSet,
    /// The write of a field its class declares no setter of, which an
    /// object constructor makes of an argument.
    Fill,
}

/// Where a callable's IR overloads are declared.
#[derive(Clone, Copy)]
pub struct Site<'a> {
    pub module: Option<&'a str>,
    /// The enclosing namespaces, then the class for a member.
    pub path: &'a [String],
    pub form: Form,
}

impl Site<'_> {
    /// `js_name` here, as a warning names it.
    fn at(&self, js_name: &str) -> String {
        let module = self.module.map(|m| format!("{m}:")).unwrap_or_default();
        let path = [self.path, &[js_name.to_string()]].concat().join(".");
        format!("{module}{path}")
    }
}

/// A callable to bind: what its bindings are named, and where they live.
#[derive(Clone, Copy)]
pub struct Callable<'a> {
    pub js_name: &'a str,
    /// The Rust name, when it is not derived from `js_name`.
    pub rust_name: Option<&'a str>,
    pub kind: SignatureKind,
    pub module: &'a ModuleContext,
    /// The scopes of its declarations, which the names in its types
    /// resolve in.
    pub scopes: &'a [ScopeId],
    /// The class a constructor makes, which the IR leaves out.
    pub constructs: Option<&'a TypeRef>,
}

/// What a setter's bindings take beside its IR overloads.
#[derive(Clone, Copy)]
pub struct Setter<'a> {
    /// What it writes, where that is its family's instantiation of a
    /// parent's rather than an overload of its own.
    pub writes: Option<&'a TypeRef>,
    /// Whether one left unbound is warned of.
    pub warn: bool,
}

/// The bindings of `callable`, from its IR overloads at `site`.
pub fn build(
    callable: &Callable<'_>,
    site: Option<Site<'_>>,
    names: &mut LocalScope,
    cgctx: Option<&CodegenContext<'_>>,
) -> Vec<FunctionSignature> {
    bind(callable, site, Reading::Plain, "", None, names, cgctx)
}

/// The bindings of the setter `callable`, from its IR overloads at `site`:
/// one per `set` member, each named as a callable's overloads are.
pub fn build_setter(
    callable: &Callable<'_>,
    site: Option<Site<'_>>,
    setter: Setter<'_>,
    names: &mut LocalScope,
    cgctx: Option<&CodegenContext<'_>>,
) -> Vec<FunctionSignature> {
    bind(
        callable,
        site,
        Reading::Plain,
        "",
        Some(setter),
        names,
        cgctx,
    )
}

/// The [`Reading::Typed`] bindings of `callable`, each named with `postfix`,
/// when any keeps a type parameter its plain binding erases.
pub(crate) fn build_typed(
    callable: &Callable<'_>,
    site: Option<Site<'_>>,
    postfix: &str,
    names: &mut LocalScope,
    cgctx: Option<&CodegenContext<'_>>,
) -> Vec<FunctionSignature> {
    bind(callable, site, Reading::Typed, postfix, None, names, cgctx)
}

fn bind(
    callable: &Callable<'_>,
    site: Option<Site<'_>>,
    reading: Reading,
    postfix: &str,
    setter: Option<Setter<'_>>,
    names: &mut LocalScope,
    cgctx: Option<&CodegenContext<'_>>,
) -> Vec<FunctionSignature> {
    let Some((cgctx, ir)) = cgctx.and_then(|c| Some((c, c.ir.as_ref()?))) else {
        return Vec::new();
    };
    let plain = reading == Reading::Plain;
    let warns = plain && setter.is_none_or(|s| s.warn);
    let (Some(site), Some(&scope)) = (site, callable.scopes.first()) else {
        if warns {
            cgctx.warn(format!(
                "`{}`: its declaration isn't the IR's; skipped",
                callable.js_name
            ));
        }
        return Vec::new();
    };
    // An accessor is named with its form, as its getter is.
    let at = || match setter {
        Some(_) => format!("`{}` ({:?})", site.at(callable.js_name), site.form),
        None => format!("`{}`", site.at(callable.js_name)),
    };
    let skip = |reason: Option<String>| {
        if warns {
            let at = at();
            cgctx.warn(match reason {
                Some(reason) => format!("{at}: no binding for {reason}; skipped"),
                None => format!("{at}: the IR declares no such member; skipped"),
            });
        }
        Vec::new()
    };
    let stated = match setter.and_then(|s| s.writes) {
        Some(t) => Some(vec![super::ir_types::Overload::writing(t.clone())]),
        None => {
            let stated = ir.callable(cgctx.gctx, &site, callable.js_name, scope, callable.scopes);
            if let (Some(_), Some(reason), true) = (&stated, ir.why(), warns) {
                let at = at();
                cgctx.warn(format!("{at}: no binding for {reason}; overload skipped"));
            }
            stated
        }
    };
    let Some(mut overloads) = stated else {
        return skip(ir.why());
    };
    if setter.is_some() {
        // A constant it writes is a value of the constant's type.
        for o in &mut overloads {
            if let [super::ir_types::Arg::Lit(v)] = &o.args[..] {
                let doc = o.doc.take();
                *o = super::ir_types::Overload::writing(v.clone());
                o.doc = doc;
            }
        }
        for p in overloads.iter_mut().flat_map(|o| &mut o.params) {
            p.name = SETTER_PARAM.to_string();
            // A property retains its value, which a view wouldn't outlive.
            if let Some(ts_gen_model::ir::SliceModeHint::View { .. }) = p.slice_mode {
                p.slice_mode = Some(ts_gen_model::ir::SliceModeHint::Copy);
            }
        }
    }
    if overloads.iter().any(|o| {
        !o.fills.is_empty()
            && o.args
                .iter()
                .any(|a| matches!(a, super::ir_types::Arg::Lit(_)))
    }) {
        return skip(Some(
            "a constant argument beside a filled dictionary".to_string(),
        ));
    }
    fold_views(cgctx.experimental_generic_mono, &mut overloads);
    // Each overload's types resolve where the type parameters it names
    // are bound.
    let mut scopes: Vec<ScopeId> = overloads
        .iter()
        .map(|o| binding_scope(cgctx, callable.scopes, o))
        .collect();
    let reads = setter.and_then(|_| read_enum(cgctx, callable, &site, scope));
    let mut kept = 0;
    for (o, &scope) in overloads.iter_mut().zip(&scopes) {
        // An enum Rust declares no type for binds per arm.
        for j in 0..o.params.len() {
            let t = &o.params[j].type_ref;
            let core = t.split_empties().map_or(t.clone(), |(core, _)| core);
            let alias = matches!(&core, TypeRef::Reference { segments, generic_args }
                if generic_args.is_empty() && !segments[0].starts_with('#'));
            let typed = cgctx.union_alias(&core, scope).is_some()
                || cgctx.enum_kind(&core, scope).is_some();
            if o.arms[j].is_none() && alias && !typed {
                o.arms[j] = o.taken[j].take();
            }
        }
        let erased = |reading| erase(cgctx, scope, &mut o.clone(), reading);
        kept += erased(Reading::Plain) - erased(Reading::Typed);
        erase(cgctx, scope, o, reading);
        o.return_type = spelled(cgctx, scope, o.return_type.clone());
        let whole = o.params.iter_mut().map(|p| &mut p.type_ref);
        for t in whole.chain(o.arms.iter_mut().flatten().flatten()) {
            *t = required(cgctx, scope, spelled(cgctx, scope, t.clone()));
        }
        if setter.is_some() {
            let whole = o.params.iter_mut().map(|p| &mut p.type_ref);
            for t in whole.chain(o.arms.iter_mut().flatten().flatten()) {
                *t = written(cgctx, scope, reads.as_ref(), t);
            }
        }
    }
    // The enum the getter reads takes the bare name, whichever arm is first.
    if let Some((read, _)) = &reads {
        let after = |t: &TypeRef| t != read;
        let arms = overloads.iter_mut().flat_map(|o| &mut o.arms).flatten();
        arms.for_each(|arms| arms.sort_by_key(after));
        let mut each: Vec<_> = overloads.into_iter().zip(scopes).collect();
        each.sort_by_key(|(o, _)| o.params.iter().all(|p| after(&p.type_ref)));
        (overloads, scopes) = each.into_iter().unzip();
    }
    if !plain && kept == 0 {
        return Vec::new();
    }
    let at = site.at(callable.js_name);
    let expansions = expansions(cgctx, &at, &overloads, &scopes, setter.is_some());
    let stated: Vec<Overload> = overloads
        .iter()
        .zip(&scopes)
        .map(|(o, &body_scope)| Overload {
            params: &o.params,
            return_type: callable.constructs.unwrap_or(&o.return_type),
            body_scope,
            throws: &o.throws,
            throws_apart: o.throws_apart,
            doc: &o.doc,
        })
        .collect();
    let spec = CallableSpec {
        js_name: callable.js_name,
        rust_name: callable.rust_name,
        kind: callable.kind,
        overloads: &stated,
    };
    build_signatures(&spec, expansions, postfix, names, Some(cgctx))
}

/// The name of a setter's value, in every binding of it.
const SETTER_PARAM: &str = "val";

/// The enum the getter of the setter `callable` reads, where it keeps
/// literals as its own variants, and what it holds.
fn read_enum(
    cgctx: &CodegenContext<'_>,
    callable: &Callable<'_>,
    site: &Site<'_>,
    scope: ScopeId,
) -> Option<(TypeRef, Vec<TypeRef>)> {
    let getter = match site.form {
        Form::StaticSet => Form::StaticGet,
        _ => Form::Get,
    };
    // Without a getter, the enum is of what the setter writes.
    let at = |form| Some(Site { form, ..*site });
    let read = [getter, site.form]
        .into_iter()
        .find_map(|form| accessor(Some(cgctx), at(form), callable.js_name, scope))?;
    let (name, kept) = crate::typemap::setter_enum(&read, Some(cgctx), scope, callable.module)?;
    Some((TypeRef::ident(name), kept))
}

/// What a setter takes to write `t`: a literal as the enum its getter
/// reads it as (`read`), so the getter's value can be passed straight
/// back, and one that enum doesn't keep as its primitive.
fn written(
    cgctx: &CodegenContext<'_>,
    scope: ScopeId,
    read: Option<&(TypeRef, Vec<TypeRef>)>,
    t: &TypeRef,
) -> TypeRef {
    // An alias of literals reads as they do.
    let all = match crate::typemap::resolve_union_aliases(t, Some(cgctx), scope) {
        TypeRef::Union(u) => u.members().to_vec(),
        t => vec![t],
    };
    match (read, t) {
        (Some((read, of)), _) if literals(&all) && all.iter().all(|l| of.contains(l)) => {
            read.clone()
        }
        (_, TypeRef::StringLiteral(_)) => TypeRef::String,
        (_, TypeRef::NumberLiteral(_)) => TypeRef::Number,
        (_, TypeRef::BooleanLiteral(_)) => TypeRef::Boolean,
        _ => t.clone(),
    }
}

/// A view the IR states beside a `buffer` overload is that buffer's bytes,
/// so they stay the one slice: the buffer has no copy of its own, and per
/// monomorphization takes a shared view itself. Where the IR states the
/// copy too (a typed array's, named beside the buffer), the buffer keeps
/// it, and the view is named after it.
fn fold_views(mono: bool, overloads: &mut Vec<super::ir_types::Overload>) {
    use ts_gen_model::ir::{Param, SliceModeHint};
    let view = |p: &Param| matches!(p.slice_mode, Some(SliceModeHint::View { .. }));
    let bytes = |t: &TypeRef| matches!(t.without_undefined(), TypeRef::TypedSlice(..));
    let mut folded = Vec::new();
    for v in 0..overloads.len() {
        let Some(j) = overloads[v].params.iter().position(view) else {
            continue;
        };
        // The overload taking `is` where the view's takes its bytes.
        let beside = |is: &dyn Fn(&Param) -> bool| {
            let v = &overloads[v].params;
            overloads.iter().position(|b| {
                let same = |(i, (b, v)): (usize, (&Param, &Param))| {
                    b.name == v.name
                        && match i == j {
                            true => is(b),
                            false => b.type_ref == v.type_ref,
                        }
                };
                b.params.len() == v.len() && b.params.iter().zip(v).enumerate().all(same)
            })
        };
        let buffer = |p: &Param| super::ir_types::buffer_pair(&p.type_ref.without_undefined());
        let Some(b) = beside(&buffer) else {
            continue;
        };
        let copied = beside(&|p| p.slice_mode.is_none() && bytes(&p.type_ref)).is_some();
        let mode = overloads[v].params[j].slice_mode;
        match (mono, mode) {
            (true, Some(SliceModeHint::View { mutable: false })) => {
                overloads[b].params[j].slice_mode = mode;
                folded.push(v);
            }
            (false, _) if !copied => {
                for arms in overloads[b].arms[j].iter_mut() {
                    arms.retain(|a| !bytes(a));
                }
            }
            _ => {}
        }
    }
    for v in folded.into_iter().rev() {
        overloads.remove(v);
    }
}

/// The first of `scopes` binding every type parameter `o` names: its own,
/// and those of its class that one of its declarations binds itself (a
/// construct signature's `new <R>`).
fn binding_scope(
    cgctx: &CodegenContext<'_>,
    scopes: &[ScopeId],
    o: &super::ir_types::Overload,
) -> ScopeId {
    use ts_gen_model::scope::Binding;
    let binds = |scope: ScopeId, name: &String| {
        matches!(
            cgctx.gctx.scopes.resolve_binding(scope, name),
            Some(Binding::TypeParam)
        )
    };
    let mut named: Vec<String> = o.tparams.clone();
    let mut name = |t: &TypeRef| {
        if let TypeRef::Reference {
            segments,
            generic_args,
        } = t
        {
            if let ([n], true) = (&segments[..], generic_args.is_empty()) {
                if !named.contains(n) && scopes.iter().any(|s| binds(*s, n)) {
                    named.push(n.clone());
                }
            }
        }
        false
    };
    for p in &o.params {
        mentions_mut(&p.type_ref, &mut name);
    }
    mentions_mut(&o.return_type, &mut name);
    let all = |scope: &&ScopeId| named.iter().all(|t| binds(**scope, t));
    *scopes.iter().find(all).unwrap_or(&scopes[0])
}

/// `t` without the `undefined` it admits, where it names a type parameter:
/// wasm-bindgen takes no `Option` of a reference to a generic type, so the
/// argument is always given.
fn required(cgctx: &CodegenContext<'_>, scope: ScopeId, t: TypeRef) -> TypeRef {
    let Some((core, n)) = t.split_empties() else {
        return t;
    };
    let mut found = Vec::new();
    crate::signatures::collect_type_params(&core, cgctx, scope, &mut found);
    match (found.is_empty(), n.admits_undefined(), n.admits_null()) {
        (false, true, true) => core.with_empties(ts_gen_model::ir::Nullability::Null),
        (false, true, false) => core,
        _ => t,
    }
}

/// Erase the type parameters of `o` no argument infers, each read at its
/// default; how many were.
fn erase(
    cgctx: &CodegenContext<'_>,
    scope: ScopeId,
    o: &mut super::ir_types::Overload,
    reading: Reading,
) -> usize {
    let mut own: Vec<TypeParam> = o
        .tparams
        .iter()
        .zip(&o.defaults)
        .map(|(name, default)| TypeParam {
            name: name.clone(),
            constraint: None,
            default: default.clone(),
        })
        .collect();
    let erased = crate::type_params::erase_uninferrable(
        &mut own,
        &mut o.params,
        &mut o.return_type,
        cgctx,
        scope,
        reading,
    );
    (o.tparams, o.defaults) = own.into_iter().map(|p| (p.name, p.default)).unzip();
    erased
}

/// Whether `arms` are an enum's of literals alone, which Rust declares as
/// an enum of its own.
fn literals(arms: &[TypeRef]) -> bool {
    arms.iter().all(|a| matches!(a, TypeRef::StringLiteral(_)))
        || crate::typemap::is_integer_literal_union(arms)
}

/// `t`, each arm of its union that names a declaration by its id named as
/// `scope` can name it: by the declaration's own name, else by its path,
/// since Rust names a setter and a variant after each arm. An arm with
/// neither keeps its id.
fn spelled(cgctx: &CodegenContext<'_>, scope: ScopeId, t: TypeRef) -> TypeRef {
    let by_id = |m: &TypeRef| super::ir_types::declared(m).is_some();
    let named = |m: &TypeRef| own_name(cgctx, scope, m).unwrap_or_else(|| m.clone());
    match &t {
        TypeRef::Union(u) if u.values().len() > 1 && u.values().iter().any(by_id) => {
            TypeRef::union(u.members().iter().map(named))
        }
        _ => t,
    }
}

/// The declaration the IR names by its id, `ours`, by its own name or its
/// path, where either names it, or an alias of it, from `scope`.
fn own_name(cgctx: &CodegenContext<'_>, scope: ScopeId, ours: &TypeRef) -> Option<TypeRef> {
    super::ir_types::declared(ours)?;
    let TypeRef::Reference {
        segments,
        generic_args,
    } = ours
    else {
        return None;
    };
    let decl = cgctx.gctx.resolve_path(scope, &segments.join("."))?;
    let own = vec![cgctx.gctx.get_type(decl).kind.name().to_string()];
    let path = cgctx.ir.as_ref().and_then(|ir| ir.location(decl));
    let names = |segments: &Vec<String>| {
        let named = cgctx.gctx.resolve_path(scope, &segments.join("."))?;
        (cgctx.aliased(named) == decl).then(|| TypeRef::Reference {
            segments: segments.clone(),
            generic_args: generic_args.clone(),
        })
    };
    names(&own).or_else(|| path.and_then(|l| names(&l.path)))
}

/// One binding: an overload at one arm of each parameter that expands.
struct Binding {
    overload: usize,
    /// Its JS arguments, a constant as the type of its value.
    params: Vec<ConcreteParam>,
    /// The string constants it passes: `(position, literal)`.
    consts: Vec<(usize, String)>,
    /// The literals it fills dictionaries with: `(position, field, literal)`.
    fills: Vec<(usize, String, String)>,
    /// The positions of the dictionaries it makes.
    made: Vec<usize>,
}

impl Binding {
    /// The literals its call passes, which name it beside a binding that
    /// doesn't pass them.
    fn tag(&self) -> Vec<&str> {
        let consts = self.consts.iter().map(|(_, v)| v.as_str());
        let mut fills: Vec<&str> = self.fills.iter().map(|f| f.2.as_str()).collect();
        fills.dedup();
        consts.chain(fills).collect()
    }

    /// [`Self::tag`] as the words of a name.
    fn tag_words(&self) -> Vec<String> {
        let constant = |(at, v): &(usize, String)| match self.params[*at].type_ref {
            TypeRef::NumberLiteral(n) => ts_gen_model::util::naming::number_literal_snake(n),
            _ => literal_snake(v),
        };
        let mut fills: Vec<String> = self.fills.iter().map(|f| literal_snake(&f.2)).collect();
        fills.dedup();
        self.consts.iter().map(constant).chain(fills).collect()
    }

    /// The parameters its caller gives.
    fn given(&self) -> Vec<ConcreteParam> {
        let constant =
            |i: &usize| self.consts.iter().any(|(at, _)| at == i) || self.made.contains(i);
        let given = self.params.iter().enumerate();
        given
            .filter(|(i, _)| !constant(i))
            .map(|(_, p)| p.clone())
            .collect()
    }
}

/// The bindings of `overloads`, in the IR's order.
fn bindings(
    cgctx: &CodegenContext<'_>,
    at: &str,
    overloads: &[super::ir_types::Overload],
    scopes: &[ScopeId],
    setter: bool,
) -> Vec<Binding> {
    use super::ir_types::Arg;
    let mut out = Vec::new();
    for (overload, o) in overloads.iter().enumerate() {
        let param = |j: usize, type_ref: TypeRef| ConcreteParam {
            name: o.params[j].name.clone(),
            type_ref,
            variadic: o.params[j].variadic,
            slice_mode: o.params[j].slice_mode,
        };
        let constant = |name: String, type_ref: TypeRef| ConcreteParam {
            name: match setter {
                true => SETTER_PARAM.to_string(),
                false => name,
            },
            type_ref,
            variadic: false,
            slice_mode: None,
        };
        let arms = |a: &Arg| match a {
            Arg::Param(j) => o.arms[*j].as_ref().map_or(1, Vec::len),
            _ => 1,
        };
        let product = o
            .args
            .iter()
            .map(arms)
            .fold(1usize, |n, arms| n.saturating_mul(arms));
        // Past the limit, every parameter is taken whole.
        let whole = product > CARTESIAN_PRODUCT_LIMIT;
        if whole {
            cgctx.warn(format!(
                "`{at}`: its `union` parameters expand to {product} bindings (above the \
                 {CARTESIAN_PRODUCT_LIMIT}-binding limit), so each is taken whole"
            ));
        }
        let mut sigs: Vec<Vec<ConcreteParam>> = vec![Vec::new()];
        for (k, a) in o.args.iter().enumerate() {
            let alternatives: Vec<ConcreteParam> = match a {
                Arg::Param(j) => match &o.arms[*j] {
                    Some(arms) if !whole => arms.iter().map(|t| param(*j, t.clone())).collect(),
                    _ => vec![param(*j, o.params[*j].type_ref.clone())],
                },
                Arg::Lit(v) => vec![constant(format!("arg{k}"), v.clone())],
                Arg::Null(name) => vec![constant(
                    name.as_deref()
                        .map_or_else(|| format!("arg{k}"), to_snake_case),
                    TypeRef::Null,
                )],
            };
            let each = sigs.len();
            for (n, alt) in alternatives.into_iter().enumerate() {
                for i in 0..each {
                    match n {
                        0 => sigs[i].push(alt.clone()),
                        _ => {
                            let mut sig = sigs[i][..k].to_vec();
                            sig.push(alt.clone());
                            sigs.push(sig);
                        }
                    }
                }
            }
        }
        let position = |j: &usize| o.args.iter().position(|a| *a == Arg::Param(*j));
        // A literal arm of a `union` parameter is a constant of its binding,
        // as one the overload passes is.
        let consts = |params: &[ConcreteParam]| -> Vec<(usize, String)> {
            let literal = |(k, p): (usize, &ConcreteParam)| match &p.type_ref {
                TypeRef::StringLiteral(v) => Some((k, v.clone())),
                TypeRef::NumberLiteral(n) => Some((k, n.to_string())),
                TypeRef::BooleanLiteral(b) => Some((k, b.to_string())),
                _ => None,
            };
            params.iter().enumerate().filter_map(literal).collect()
        };
        let fills = o
            .fills
            .iter()
            .filter_map(|(j, field, literal)| Some((position(j)?, field.clone(), literal.clone())));
        let fills: Vec<(usize, String, String)> = fills.collect();
        let made: Vec<usize> = o.made.iter().filter_map(position).collect();
        out.extend(sigs.into_iter().map(|params| Binding {
            overload,
            consts: consts(&params),
            params,
            fills: fills.clone(),
            made: made.clone(),
        }));
    }
    // A binding that takes what an earlier one does, as Rust reads their
    // types, and passes the same constants is that binding.
    let global = ModuleContext::Global;
    let rendered = |b: &Binding| -> Vec<String> {
        let scope = scopes[b.overload];
        let param = |p: &ConcreteParam| match &p.type_ref {
            TypeRef::StringLiteral(v) => format!("{v:?}"),
            TypeRef::NumberLiteral(n) => n.to_string(),
            TypeRef::BooleanLiteral(b) => b.to_string(),
            TypeRef::Null => "null".to_string(),
            _ => {
                let ty = render_param_type(p, Some(cgctx), scope, &global);
                // A variadic renders like the list it spreads, and a view
                // like a copy, but each is a distinct call.
                let spread = if p.variadic { "..." } else { "" };
                let attr = param_attr(p, Some(cgctx), scope);
                format!("{spread}{}: {attr} {ty}", p.name)
            }
        };
        b.params.iter().map(param).collect()
    };
    let mut kept: Vec<(Binding, Vec<String>)> = Vec::new();
    for b in out {
        let r = rendered(&b);
        let same = |(k, kr): &(Binding, Vec<String>)| {
            (k.params == b.params || *kr == r) && k.fills == b.fills && k.made == b.made
        };
        if !kept.iter().any(same) {
            kept.push((b, r));
        }
    }
    kept.into_iter().map(|(b, _)| b).collect()
}

/// The bindings of `overloads`, named apart.
///
/// A literal every binding passes names nothing. One that another binding
/// doesn't pass names its own (`close_now()` beside `close()`), and the
/// parameters of the bindings passing it name them among themselves, as
/// those of the bindings passing none do: `get_text(key)` and
/// `get_text_with_slice(keys)` beside `get(key)`.
fn expansions(
    cgctx: &CodegenContext<'_>,
    at: &str,
    overloads: &[super::ir_types::Overload],
    scopes: &[ScopeId],
    setter: bool,
) -> Vec<ExpandedSignature> {
    let bindings = bindings(cgctx, at, overloads, scopes, setter);
    // A setter's value has no name of its own to give an arm.
    let named_apart = |given: &[Vec<ConcreteParam>], scope: ScopeId| match setter {
        true => compute_suffixes(given),
        false => compute_suffixes_in(given, cgctx, scope),
    };
    let tagged = bindings.iter().any(|b| b.tag() != bindings[0].tag());
    let mut groups: Vec<Vec<usize>> = Vec::new();
    for (i, b) in bindings.iter().enumerate() {
        match groups
            .iter_mut()
            .find(|g| !tagged || bindings[g[0]].tag() == b.tag())
        {
            Some(g) => g.push(i),
            None => groups.push(vec![i]),
        }
    }
    let mut out: Vec<Option<ExpandedSignature>> = bindings.iter().map(|_| None).collect();
    let mut order = Vec::with_capacity(bindings.len());
    // A group's bindings and what each is given, the one taking the bare
    // name first: the first overload's shortest binding, or a shorter one
    // it extends.
    let primary_first = |mut group: Vec<usize>| {
        let mut given: Vec<Vec<ConcreteParam>> =
            group.iter().map(|&i| bindings[i].given()).collect();
        let first = bindings[group[0]].overload;
        let of_first = group
            .iter()
            .take_while(|&&i| bindings[i].overload == first)
            .count();
        if let Some(primary) = primary_expansion(&given, of_first) {
            given[..=primary].rotate_right(1);
            group[..=primary].rotate_right(1);
        }
        let scope = scopes[first];
        // An omittable argument is the same type as the one given.
        for p in given.iter_mut().flatten() {
            p.type_ref = nameable(cgctx, scope, &p.type_ref.without_undefined());
        }
        (group, given, scope)
    };
    // What the binding with the bare name is given, which a binding
    // filling a dictionary is named beside.
    let bare: Vec<ConcreteParam> = groups
        .iter()
        .find(|g| bindings[g[0]].tag().is_empty())
        .map(|g| primary_first(g.clone()).1.swap_remove(0))
        .unwrap_or_default();
    for group in groups {
        let (group, given, scope) = primary_first(group);
        let filling =
            tagged && bindings[group[0]].consts.is_empty() && !bindings[group[0]].fills.is_empty();
        let suffixes = match filling {
            // Named by the parameters it keeps beyond the bare binding's,
            // if any.
            true => {
                let beside = [vec![bare.clone()], given.clone()].concat();
                let mut suffixes = named_apart(&beside, scope).split_off(1);
                for (suffix, given) in suffixes.iter_mut().zip(&given) {
                    if *given == bare {
                        suffix.clear();
                    }
                }
                suffixes
            }
            false => named_apart(&given, scope),
        };
        let tag = bindings[group[0]].tag_words();
        let tag = match tagged && !tag.is_empty() {
            true => format!("_{}", tag.join("_")),
            false => String::new(),
        };
        for ((&i, mut suffix), given) in group.iter().zip(suffixes).zip(&given) {
            let b = &bindings[i];
            // A binding passing only `null` never takes the bare name,
            // which reads as omitting the arguments.
            if suffix.is_empty()
                && !given.is_empty()
                && given.iter().all(|p| p.type_ref == TypeRef::Null)
            {
                let beside = [Vec::new(), given.clone()];
                suffix = named_apart(&beside, scope).pop().unwrap_or_default();
            }
            let literal_arms = match b.consts.is_empty() {
                true => Vec::new(),
                false => vec![LiteralArm {
                    values: b.consts.clone(),
                    overload: b.overload,
                }],
            };
            out[i] = Some(ExpandedSignature {
                overload: b.overload,
                name_suffix: format!("{tag}{suffix}"),
                params: b.params.clone(),
                literal_arms,
                fills: b.fills.clone(),
                made: b.made.clone(),
            });
            order.push(i);
        }
    }
    order.into_iter().filter_map(|i| out[i].take()).collect()
}

/// `t` as a `_with_` suffix names it: a declaration the model names by its
/// id by its own name.
pub(crate) fn nameable(cgctx: &CodegenContext<'_>, scope: ScopeId, t: &TypeRef) -> TypeRef {
    if let Some((core, n)) = t.split_empties() {
        return nameable(cgctx, scope, &core).with_empties(n);
    }
    let TypeRef::Reference { segments, .. } = t else {
        return t.clone();
    };
    // An alias of anything but a union is named as what it lowers to.
    if super::ir_types::declared(t).is_none() {
        let target = cgctx.resolve_alias_instance(t, scope).or_else(|| {
            let (target, _) = cgctx.resolve_alias(&segments.join("."), scope)?;
            Some(target.into_owned())
        });
        match target {
            Some(TypeRef::Union(_)) | None => {}
            Some(target) if target != *t => return nameable(cgctx, scope, &target),
            Some(_) => {}
        }
    }
    let name = match cgctx.gctx.resolve_path(scope, &segments.join(".")) {
        Some(id) if super::ir_types::declared(t).is_some() => {
            cgctx.gctx.get_type(id).kind.name().to_string()
        }
        _ => return t.clone(),
    };
    TypeRef::Reference {
        segments: vec![name],
        generic_args: Vec::new(),
    }
}

/// Whether the accessor `js_name` at `site` has no binding, the IR not
/// stating one: it is skipped, with a warning unless the lowering gave
/// its own.
pub fn unread(
    cgctx: Option<&CodegenContext<'_>>,
    site: Option<Site<'_>>,
    js_name: &str,
    scope: ScopeId,
) -> bool {
    let Some((c, ir)) = cgctx.and_then(|c| Some((c, c.ir.as_ref()?))) else {
        return false;
    };
    let Some(site) = site else {
        c.warn(format!(
            "`{js_name}`: its declaration isn't the IR's; skipped"
        ));
        return true;
    };
    let why = match ir.accessors(c.gctx, &site, js_name, scope) {
        Some(_) => return false,
        None => ir.why(),
    };
    let at = site.at(js_name);
    c.warn(match why {
        Some(reason) => format!("`{at}` ({:?}): no binding for {reason}; skipped", site.form),
        None => format!(
            "`{at}` ({:?}): the IR declares no such member; skipped",
            site.form
        ),
    });
    true
}

/// What the getter `js_name` at `site` reads.
pub fn accessor(
    cgctx: Option<&CodegenContext<'_>>,
    site: Option<Site<'_>>,
    js_name: &str,
    scope: ScopeId,
) -> Option<TypeRef> {
    let (cgctx, site) = (cgctx?, site?);
    let ir = cgctx.ir.as_ref()?;
    let (arms, _) = ir.accessors(cgctx.gctx, &site, js_name, scope)?;
    Some(spelled(cgctx, scope, TypeRef::union(arms)))
}

/// Visit `t` and every type it holds.
fn mentions_mut(t: &TypeRef, f: &mut impl FnMut(&TypeRef) -> bool) {
    f(t);
    match t {
        TypeRef::Union(u) => u.members().iter().for_each(|t| mentions_mut(t, f)),
        TypeRef::Array(t) => mentions_mut(t, f),
        TypeRef::Tuple(ts) => ts.iter().for_each(|t| mentions_mut(t, f)),
        TypeRef::Reference { generic_args, .. } => {
            generic_args.iter().for_each(|t| mentions_mut(t, f))
        }
        TypeRef::Function(sig) => {
            sig.params.iter().for_each(|p| mentions_mut(&p.type_ref, f));
            mentions_mut(&sig.return_type, f);
        }
        _ => {}
    }
}

pub(crate) fn mentions(t: &TypeRef, f: &impl Fn(&TypeRef) -> bool) -> bool {
    f(t) || match t {
        TypeRef::Union(u) => u.members().iter().any(|t| mentions(t, f)),
        TypeRef::Array(t) => mentions(t, f),
        TypeRef::Tuple(ts) => ts.iter().any(|t| mentions(t, f)),
        TypeRef::Reference { generic_args, .. } => generic_args.iter().any(|t| mentions(t, f)),
        TypeRef::Function(sig) => {
            sig.params.iter().any(|p| mentions(&p.type_ref, f)) || mentions(&sig.return_type, f)
        }
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use crate::{generate_dts, GenerateOptions};

    /// The bindings of `src`.
    fn bound(src: &str) -> String {
        generate_dts(src, &GenerateOptions::new())
    }

    /// The per-monomorphization bindings of `src`, catching.
    fn bound_mono(src: &str) -> String {
        let options = GenerateOptions::new()
            .experimental_generic_mono(true)
            .fallible(true);
        generate_dts(src, &options)
    }

    #[test]
    fn a_factory_passes_null_only_where_its_constructor_takes_it() {
        // `new file(path: str)` and `new none()`, over one `set path()`.
        let src = r#"
            type Upload = { kind: "file"; path: string } | { kind: "none"; path?: null };
            declare function upload(upload: Upload): void;
        "#;
        let code = bound(src);
        assert!(
            code.contains("pub fn new_file(path: &str) -> Upload"),
            "{code}"
        );
        assert!(code.contains("pub fn new_none() -> Upload"), "{code}");
        assert!(!code.contains("fn new_file_with_null"), "{code}");
    }

    #[test]
    fn a_constructor_filling_a_literal_is_named_for_it() {
        // `new(count: f64)` and `new()`, which fills `count = "auto"`.
        let src = r#"
            interface Sized { readonly count: 1 | 2 | "auto" }
            interface Feedback { readonly value: -1 | 1 | null }
        "#;
        let code = bound_mono(src);
        for stated in [
            "pub fn new(count: f64) -> Sized_ {",
            "pub fn new_auto() -> Sized_ {",
            "inner.__set_count_str(\"auto\");",
            "pub fn new_with_null() -> Feedback {",
            "\n    fn set_value_with_null(&self) {",
        ] {
            assert!(code.contains(stated), "{stated}\n{code}");
        }
    }

    #[test]
    fn literals_instantiating_a_parameter_are_their_enum_or_string() {
        let src = r#"
            type M = "a" | "b";
            interface B<T> { v: T }
            interface X { f(b: B<"c" | "d">): void; h(b: B<M | "e">): void; g(): B<"c" | "d"> }
        "#;
        let mono = bound_mono(src);
        for stated in [
            "b: &B<COrD>",
            "b: &B<AOrBOrE>",
            "-> Result<B<COrD>, JsValue>",
        ] {
            assert!(mono.contains(stated), "{stated}\n{mono}");
        }
        assert!(!mono.contains("fn g_js_string"), "{mono}");
        let default = bound(src);
        assert_eq!(default.matches("b: &B<JsString>").count(), 4, "{default}");
    }

    #[test]
    fn a_namespaces_alias_is_numbered_after_the_roots() {
        let src = r#"
            declare namespace Shadow {
                type Value = string | boolean;
                function val(v: Value): Value;
            }
            type Value = string | number;
            declare function val(v: Value): Value;
        "#;
        let code = bound_mono(src);
        let root = code.find("pub enum ValueKind {").unwrap();
        assert!(code[root..].contains("F64(f64),"), "{code}");
        assert!(code.contains("pub enum ValueKind2 {"), "{code}");
    }

    #[test]
    fn unions_whose_shapes_share_an_arm_are_named_as_they_read() {
        let src = r#"
            interface Alpha { a: string }
            interface Beta { b: string }
            interface Gamma { c: number }
            interface One { readonly out: Alpha | string | Beta }
            interface Two { readonly other: Beta | Gamma | string }
        "#;
        let code = bound_mono(src);
        for stated in [
            "pub fn out(this: &One) -> StrOrObject;",
            "pub fn other(this: &Two) -> StrOrObject;",
        ] {
            assert!(code.contains(stated), "{stated}\n{code}");
        }
    }

    #[test]
    fn a_union_over_a_redeclared_name_is_its_own_enum() {
        let src = r#"
            declare class Foo { a: number }
            declare class Bar { b: string }
            declare function either(): Foo | Bar;
            declare namespace Shadow {
                class Foo { x: number }
                function either(): Foo | Bar;
            }
        "#;
        let code = bound_mono(src);
        for stated in [
            "pub fn either() -> Result<FooOrBar, JsValue>;",
            "pub fn either() -> Result<FooOrBar2, JsValue>;",
            "Foo(shadow::Foo),",
        ] {
            assert!(code.contains(stated), "{stated}\n{code}");
        }
    }

    #[test]
    fn a_union_a_namespaces_alias_declares_reads_as_the_alias_does() {
        let src = r#"
            declare namespace NS {
                type Keyish = number | string | any[];
                interface C { readonly k: Keyish; readonly k2: number | string | any[] }
            }
            interface D { readonly k3: number | string | any[] }
        "#;
        let code = bound_mono(src);
        for stated in [
            "pub fn k(this: &C) -> F64OrStrOrAnyArray;",
            "pub fn k2(this: &C) -> F64OrStrOrAnyArray;",
            "pub fn k3(this: &D) -> F64OrStrOrAnyArray;",
        ] {
            assert!(code.contains(stated), "{stated}\n{code}");
        }
    }

    #[test]
    fn a_string_beside_its_literals_takes_any_string() {
        let src = r#"
            interface Open { mode: "x" | string }
            declare function setMode(mode: "a" | "b" | string): void;
        "#;
        let code = bound_mono(src);
        let like = "impl ::wasm_bindgen::JsStringLike";
        for stated in [
            format!("pub fn set_mode(this: &Open, val: {like});"),
            format!("pub fn new(mode: {like}) -> Open {{"),
            format!("pub fn set_mode(mode: {like}) -> Result<(), JsValue>;"),
        ] {
            assert!(code.contains(&stated), "{stated}\n{code}");
        }
    }

    #[test]
    fn a_union_over_a_type_parameter_reads_erased() {
        let src = r#"
            interface H<T> { next: H<T> | T; m(): T | string }
        "#;
        let code = bound_mono(src);
        for stated in [
            "pub fn next<T>(this: &H<T>) -> JsValue;",
            "pub fn m<T>(this: &H<T>) -> Result<JsValue, JsValue>;",
        ] {
            assert!(code.contains(stated), "{stated}\n{code}");
        }
        assert!(!code.contains("pub enum"), "{code}");
    }

    #[test]
    fn an_overload_that_cant_be_stated_leaves_the_others_bound() {
        let ir = "ir 1;\n\nclass K {\n  m(a: f64);\n  @js(name = \"m\", this = target)\n  \
                  mOn(target: K, a: f64);\n}\n";
        let ir = ts_gen_abi::text::parse(ir).unwrap();
        let options = GenerateOptions::new();
        let (code, diagnostics) = crate::generate_from_ir(ir, None, |_| {}, &options).unwrap();
        assert!(code.contains("pub fn m(this: &K, a: f64);"), "{code}");
        let warnings: Vec<&str> = diagnostics
            .diagnostics
            .iter()
            .map(|d| d.message.as_str())
            .collect();
        let skipped = "`K.m`: no binding for `@js(this)`; overload skipped";
        assert_eq!(warnings, [skipped]);
    }

    #[test]
    fn an_undefined_argument_is_left_to_the_default_it_equals_per_monomorphization() {
        // `T` erases to `Fetcher`'s `undefined`, as `Pair`'s `B` is given.
        let src = r#"
            declare class Fetcher<T = undefined> { t: T }
            declare class Pair<A = undefined, B = undefined> { a: A; b: B }
            declare class Stub {
                getEntrypoint<T>(name?: string): Fetcher<T>;
                given(): Fetcher<undefined>;
                last(): Pair<number, undefined>;
                first(): Pair<undefined, number>;
            }
        "#;
        let code = bound_mono(src);
        for stated in [
            "pub fn get_entrypoint(this: &Stub) -> Result<Fetcher, JsValue>;",
            "pub fn get_entrypoint_typed<T>(this: &Stub) -> Result<Fetcher<T>, JsValue>;",
            "pub fn given(this: &Stub) -> Result<Fetcher, JsValue>;",
            "pub fn last(this: &Stub) -> Result<Pair<f64>, JsValue>;",
            "pub fn first(this: &Stub) -> Result<Pair<(), f64>, JsValue>;",
        ] {
            assert!(code.contains(stated), "{stated}\n{code}");
        }
    }

    #[test]
    fn an_argument_is_a_default_where_it_names_what_the_default_names() {
        // `D` is `NS.D` in `NS`, and the global `D` outside it.
        let src = r#"
            declare class D { g: number }
            declare namespace NS {
                class D { n: number }
                interface G<T = D> { v: T }
                function inside(g: G<D>): G<D>;
            }
            interface Pair<A = string, B = A> { a: A; b: B }
            declare function outside(g: NS.G<D>): NS.G<D>;
            declare function named(g: NS.G<NS.D>): NS.G<NS.D>;
            declare function passed<A>(pair: Pair<string, A>): void;
            declare class Signal { kind: string }
            declare class Progress<T extends Signal = Signal> extends Signal { source: T }
            interface Signals { progress: Progress; done: Signal }
            declare class Emitter {
                on<K extends keyof Signals>(kind: K, listener: (signal: Signals[K]) => any): void;
            }
        "#;
        let code = bound(src);
        for stated in [
            "pub fn inside(g: &G) -> G;",
            "pub fn outside(g: &ns::G<D>) -> ns::G<D>;",
            "pub fn named(g: &ns::G) -> ns::G;",
            "pub fn passed<A: ::wasm_bindgen::JsGeneric>(pair: &Pair<JsString, A>);",
            // The erased `Signals[K]` names `Progress<Signal>` by absolute paths.
            "pub fn on(this: &Emitter, kind: &str, listener: &Function<fn(Signal) -> JsValue>);",
        ] {
            assert!(code.contains(stated), "{stated}\n{code}");
        }
        let code = bound_mono(src);
        for stated in [
            "pub fn inside(g: &G) -> Result<G, JsValue>;",
            "pub fn outside(g: &ns::G<D>) -> Result<ns::G<D>, JsValue>;",
            "pub fn named(g: &ns::G) -> Result<ns::G, JsValue>;",
            "pub fn passed<A>(pair: &Pair<String, A>) -> Result<(), JsValue>;",
            "listener: &Function<fn(Signal) -> JsValue>,",
        ] {
            assert!(code.contains(stated), "{stated}\n{code}");
        }
    }

    #[test]
    fn a_primitive_default_is_native_per_monomorphization() {
        let src = r#"
            declare class Named<T = string> { value: T }
            declare class Counted<T = number> { value: T }
            declare class Flagged<T = boolean> { value: T }
            declare class Stamped<T = Date> { value: T }
            declare class Pair<A = string, B = A> { first: A; second: B }
            declare class Label extends Named {}
            declare function same(named: Named<string>): Named<string>;
            declare function other(named: Named<number>): Named<number>;
            declare function pair(): Pair;
            declare function mixed(): Pair<string, number>;
        "#;
        let code = bound_mono(src);
        for stated in [
            "pub type Named<T = String>;",
            "pub type Counted<T = f64>;",
            "pub type Flagged<T = bool>;",
            "pub type Stamped<T = Date>;",
            "pub type Pair<A = String, B = A>;",
            "extends = Named ,",
            // A written argument at the default is the bare name.
            "pub fn same(named: &Named) -> Result<Named, JsValue>;",
            "pub fn other(named: &Named<f64>) -> Result<Named<f64>, JsValue>;",
            "pub fn pair() -> Result<Pair, JsValue>;",
            "pub fn mixed() -> Result<Pair<String, f64>, JsValue>;",
        ] {
            assert!(code.contains(stated), "{stated}\n{code}");
        }
        // Erased, a default is the handle a type argument is.
        let code = bound(src);
        for stated in [
            "pub type Named<T: ::wasm_bindgen::JsGeneric = JsString>;",
            "pub type Counted<T: ::wasm_bindgen::JsGeneric = Number>;",
            "pub type Flagged<T: ::wasm_bindgen::JsGeneric = Boolean>;",
            "pub type Stamped<T: ::wasm_bindgen::JsGeneric = Date>;",
            "pub fn same(named: &Named) -> Named;",
            "pub fn other(named: &Named<Number>) -> Named<Number>;",
        ] {
            assert!(code.contains(stated), "{stated}\n{code}");
        }
    }

    #[test]
    fn a_generic_alias_instance_is_taken_whole_as_its_enum() {
        // `LooseStr` is no `union` in the IR, and no alias in Rust.
        let src = r#"
            type Loose<T> = T | number;
            declare function loose(x: Loose<string>): void;
            declare function later(x: Loose<string> | undefined, y: string): void;
        "#;
        for code in [bound(src), bound_mono(src)] {
            assert_eq!(bindings(&code, "loose"), ["loose"]);
            assert!(!code.contains("x: &JsValue"), "{code}");
        }
        let code = bound(src);
        assert!(
            code.contains("pub fn loose(x: impl ::core::convert::Into<LooseStr>)"),
            "{code}"
        );
        assert!(
            code.contains("pub fn later(x: Option<LooseStr>, y: &str)"),
            "{code}"
        );
        assert!(code.contains("impl ::core::convert::From<f64> for LooseStr"));
        assert!(bound_mono(src).contains("pub fn loose(x: impl LooseStr)"));
        // A result reads that enum too, whichever is declared first.
        let declared = |code: &str| {
            code.matches("enum LooseStr {").count() + code.matches("trait LooseStr:").count()
        };
        for read in [
            format!("{src} declare function read(): Loose<string>;"),
            format!("declare function read(): Loose<string>; {src}"),
        ] {
            let code = bound(&read);
            assert_eq!(declared(&code), 1, "{code}");
            assert!(code.contains("pub fn read() -> LooseStr;"), "{code}");
            assert!(
                code.contains("pub fn loose(x: impl ::core::convert::Into<LooseStr>)"),
                "{code}"
            );
            let code = bound_mono(&read);
            assert_eq!(declared(&code), 1, "{code}");
            assert!(
                code.contains("pub fn read() -> Result<LooseStrKind, JsValue>;"),
                "{code}"
            );
            assert!(code.contains("pub fn loose(x: impl LooseStr)"), "{code}");
        }
    }

    #[test]
    fn a_null_argument_is_named_as_its_parameter_in_snake_case() {
        let src = "declare function clearTimeout(timeoutId: number | null): void;";
        let code = bound(src);
        assert!(
            code.contains("fn __clear_timeout_with_null(timeout_id: &::wasm_bindgen::JsValue);"),
            "{code}"
        );
    }

    #[test]
    fn a_constructor_filling_a_dictionary_has_its_typed_twin() {
        let src = r#"
            interface Tagged<Type> { type: Type; size?: number }
            interface Source<R> { type?: undefined; pull?(chunk: R): void }
            declare class Stream<R = any> {
                constructor(source: Tagged<"bytes">);
                constructor(source?: Source<R>);
                first(): R;
            }
        "#;
        let code = bound(src);
        for stated in [
            "pub fn new_bytes_with_source(source: &Tagged) -> Result<Stream, JsValue>",
            "pub fn new_bytes_with_source_typed(source: &Tagged) -> Result<Stream<R>, JsValue>",
        ] {
            assert!(code.contains(stated), "{stated}\n{code}");
        }
        // A dictionary of the literal alone is the call's to make.
        let made = src.replace("Tagged<\"bytes\">", "{ type: \"bytes\" }");
        assert!(bound(&made).contains("pub fn new_bytes() -> Result<Stream, JsValue>"));
        // A field declared by the literal names nothing: its type does.
        let src = src.replace("Tagged<\"bytes\">", "{ type: \"bytes\"; size?: number }");
        let code = bound(&src);
        for stated in [
            "pub fn new_with_stream_source(source: &StreamSource) -> Result<Stream, JsValue>;",
            "pub fn new_with_stream_source_typed<R: ::wasm_bindgen::JsGeneric>(",
        ] {
            assert!(code.contains(stated), "{stated}\n{code}");
        }
    }

    #[test]
    fn only_the_first_arm_of_an_omittable_union_takes_the_option() {
        // `always` can't leave `a` out, so each arm passes `undefined`;
        // a literal arm never does.
        let src = r#"
            declare class Url {}
            declare function chain(a?: string | string[] | Url, b?: number): void;
            declare function always(a: string[] | Url | "x" | undefined, b: number): void;
            declare function lit(a?: "x" | Url, b?: number): void;
        "#;
        let code = bound(src);
        for stated in [
            "pub fn chain_with_str_and_b(a: Option<&str>, b: f64);",
            "pub fn chain_with_slice_and_b(a: &[String], b: f64);",
            "pub fn chain_with_url_and_b(a: &Url, b: f64);",
            "pub fn always(a: Option<&[String]>, b: f64);",
            "pub fn always_with_url(a: Option<&Url>, b: f64);",
            "pub fn always_x(b: f64)",
            "pub fn lit_x_with_b(b: f64)",
            "pub fn lit_with_a_and_b(a: &Url, b: f64);",
        ] {
            assert!(code.contains(stated), "{stated}\n{code}");
        }
        // Per monomorphization an arm that is always given is generic.
        let code = bound_mono(src);
        for stated in [
            "pub fn chain_with_str_and_b(a: Option<&str>, b: f64)",
            "pub fn always(a: Option<&[String]>, b: f64)",
        ] {
            assert!(code.contains(stated), "{stated}\n{code}");
        }
        assert_eq!(
            code.matches("a: &[impl ::wasm_bindgen::JsStringLike]")
                .count(),
            2
        );
    }

    #[test]
    fn a_view_beside_its_buffer_is_the_buffers_bytes() {
        let src = r#"
            /** @param data {@slice view} read before the call returns */
            declare function peek(data: ArrayBuffer | ArrayBufferView): string;
            /** @param data {@slice mut view} */
            declare function scramble(data: ArrayBuffer | ArrayBufferView): void;
        "#;
        let code = bound(src);
        assert_eq!(
            bindings(&code, "peek"),
            ["peek", "peek_with_typed_array", "peek_with_slice"]
        );
        assert_eq!(
            bindings(&code, "scramble"),
            [
                "scramble",
                "scramble_with_typed_array",
                "scramble_with_slice"
            ]
        );
        for stated in [
            r#"pub fn peek_with_slice(#[wasm_bindgen(slice = "view")] data: &[u8]) -> String;"#,
            r#"pub fn scramble_with_slice(#[wasm_bindgen(slice = "view")] data: &mut [u8]);"#,
        ] {
            assert!(code.contains(stated), "{stated}\n{code}");
        }
        // `impl BufferSourceLike` takes the shared view itself.
        let code = bound_mono(src);
        assert_eq!(bindings(&code, "peek"), ["peek"]);
        assert_eq!(
            bindings(&code, "scramble"),
            ["scramble", "scramble_with_slice"]
        );
        let view = r#"#[wasm_bindgen(slice = "view")] data: impl ::js_sys::BufferSourceLike"#;
        assert_eq!(code.matches(view).count(), 2, "{code}");
    }

    #[test]
    fn a_copy_the_ir_states_is_the_slice_in_both_modes() {
        // The `Uint8Array` has a copy, so the view is named after it.
        let src = r#"
            /** @param data {@slice view} read before the call returns */
            declare function peek(data: ArrayBuffer | ArrayBufferView | Uint8Array): void;
        "#;
        let copy = r#"pub fn peek_with_slice(#[wasm_bindgen(slice = "copy")] data: &[u8])"#;
        let code = bound(src);
        assert!(code.contains(copy), "{code}");
        let view = r#"pub fn peek_with_data_slice(#[wasm_bindgen(slice = "view")] data: &[u8])"#;
        assert!(code.contains(view), "{code}");
        let code = bound_mono(src);
        assert!(code.contains(copy), "{code}");
        assert!(!code.contains("peek_with_data_slice"), "{code}");
    }

    #[test]
    fn a_list_of_a_named_union_takes_its_enum_per_monomorphization() {
        let src = r#"
            declare class Blob {}
            type Part = Blob | string;
            type BlobPart = ArrayBuffer | ArrayBufferView | Blob | string;
            declare function simple(parts: Part[]): void;
            declare function buffers(parts: BlobPart[]): void;
            declare function read(): Part[];
        "#;
        // Whether or not a result read the same arms first.
        for src in [
            src.to_string(),
            format!("declare function pair(): Blob | string; {src}"),
        ] {
            let code = bound_mono(&src);
            for stated in [
                "pub fn simple(parts: &[PartKind])",
                "pub fn buffers(parts: &[BlobPartKind])",
                "pub fn read() -> Result<Vec<PartKind>, JsValue>",
            ] {
                assert!(code.contains(stated), "{stated}\n{code}");
            }
        }
    }

    #[test]
    fn a_list_argument_of_the_literals_its_result_reads_takes_the_results_enum() {
        let src = "declare function levels(values: (1 | 2)[]): (1 | 2)[];";
        let code = bound_mono(src);
        let stated = "pub fn levels(values: &[V1OrV2]) -> Result<Vec<V1OrV2>, JsValue>;";
        assert!(code.contains(stated), "{code}");
    }

    #[test]
    fn an_i64_is_a_value_and_a_bigint_a_handle() {
        // `arr<i64>` is the `Array` of values a `{@slice array}` asks for,
        // beside the `arr<bigint>` of handles.
        let src = r#"
            /** @param values {@slice array} */
            declare function words(values: BigInt64Array | bigint[]): void;
            /** @tw-abi i64 */
            declare function last(): bigint;
            declare function plain(v: bigint): bigint[];
        "#;
        let code = bound(src);
        for stated in [
            "pub fn words_with_slice(#[wasm_bindgen(slice = \"array\")] values: &[i64]);",
            "pub fn words_with_values_slice(values: &[BigInt]);",
            "pub fn last() -> i64;",
            "pub fn plain(v: &BigInt) -> Vec<BigInt>;",
        ] {
            assert!(code.contains(stated), "{stated}\n{code}");
        }
    }

    #[test]
    fn a_field_its_dictionary_declares_by_a_literal_is_not_filled() {
        // `StoreReader::new()` sets `mode`, so the call has nothing to add.
        let src = r#"
            interface Store { open(reader: { mode: "byob"; size?: number }): string }
        "#;
        let code = bound(src);
        let stated = "pub fn open(this: &Store, reader: &StoreReader) -> String;";
        assert!(code.contains(stated), "{code}");
    }

    #[test]
    fn a_filled_binding_is_named_by_its_literal_then_the_parameters_it_keeps() {
        let src = r#"
            interface GetOptions<Type> { type: Type; ttl?: number }
            interface Store {
                read(key: string): string;
                read(key: string, options?: GetOptions<"text">): string;
                read(key: string, options?: GetOptions<"json">): number;
                parse(options: GetOptions<"a">): string;
                parse(options: GetOptions<"b">): number;
                tail(options: GetOptions<"lines">): string;
            }
        "#;
        let code = bound(src);
        for stated in [
            "pub fn read(this: &Store, key: &str)",
            "pub fn read_text_with_options(&self, key: &str, options: &GetOptions)",
            "pub fn read_json_with_options(&self, key: &str, options: &GetOptions)",
            "pub fn parse_a_with_options(&self, options: &GetOptions)",
            "pub fn parse_b_with_options(&self, options: &GetOptions)",
            "pub fn tail(&self, options: &GetOptions)",
        ] {
            assert!(code.contains(stated), "{stated}\n{code}");
        }
    }

    #[test]
    fn a_setter_of_an_enum_extending_another_takes_that_enum_too() {
        // `set country(value: Code | "T1")` in the IR.
        let src = r#"
            type Code = "AA" | "BB";
            interface Props { country?: Code | "T1"; format: Code | "error" }
        "#;
        let code = bound(src);
        for stated in [
            "pub fn set_country(this: &Props, val: CodeOrT1);",
            "pub fn set_country_with_code(this: &Props, val: Code);",
            "pub fn new(format: CodeOrError) -> Props",
            "pub fn new_with_code(format: Code) -> Props",
        ] {
            assert!(code.contains(stated), "{stated}\n{code}");
        }
    }

    #[test]
    fn a_setter_takes_a_literal_as_its_getter_reads_it() {
        // `set buffer(Float64Array)` and `set buffer(f64[])`, a `null` arm,
        // `set mode("x" | "y")` beside `@js(name = "mode", args = (true))
        // set modeTrue()`, and a lone `set kindBytes()`.
        let src = r#"
            interface Opts {
                buffer?: Float64Array | number[];
                label?: string | null;
                mode?: true | "x" | "y";
                digits?: "auto" | 0 | 1;
                either?: "a" | number;
                kind: "bytes";
            }
        "#;
        let code = bound(src);
        for stated in [
            "pub fn set_buffer(this: &Opts, val: &Float64Array);",
            r#"pub fn set_buffer_with_slice(this: &Opts, #[wasm_bindgen(slice = "copy")] val: &[f64]);"#,
            "pub fn set_label(this: &Opts, val: &str);",
            "pub fn set_label_with_null(&self)",
            "pub fn mode(this: &Opts) -> Option<BoolOrXOrY>;",
            "pub fn set_mode(this: &Opts, val: BoolOrXOrY);",
            "pub fn set_mode_with_bool(this: &Opts, val: bool);",
            "pub fn digits(this: &Opts) -> Option<AutoOrF64>;",
            "pub fn set_digits(this: &Opts, val: AutoOrF64);",
            "pub fn set_digits_with_f64(this: &Opts, val: f64);",
            "pub fn set_either(this: &Opts, val: AOrF64);",
            "pub fn set_either_with_f64(this: &Opts, val: f64);",
            "pub fn set_kind(this: &Opts, val: &str);",
            "pub fn new() -> Opts",
            r#"inner.set_kind("bytes");"#,
            "pub fn mode(self, val: BoolOrXOrY) -> Self",
            "pub fn mode_with_bool(self, val: bool) -> Self",
            "pub fn digits(self, val: AutoOrF64) -> Self",
        ] {
            assert!(code.contains(stated), "{stated}\n{code}");
        }
        assert!(!code.contains("enum XOrY "), "{code}");
    }

    #[test]
    fn a_constant_is_passed_at_its_parameters_type() {
        let src = r#"
            declare class K {
                setMode(value: true | "x"): void;
                step(by: 1, flag: false): void;
            }
        "#;
        let code = bound(src);
        for stated in [
            "fn __set_mode_true(this: &K, arg0: bool);",
            "self.__set_mode_true(true)",
            r#"self.__set_mode_x("x")"#,
            "fn __step(this: &K, arg0: f64, arg1: bool);",
            "self.__step(1.0, false)",
        ] {
            assert!(code.contains(stated), "{stated}\n{code}");
        }
    }

    #[test]
    fn a_factory_takes_the_fields_its_constructor_fills() {
        // `new(name: str, maybe: str?, role: "user" | Str, kind: "a" | "b")`:
        // an argument that can be `undefined` is left to the builder.
        let src = r#"
            interface P {
                name: string;
                maybe: string | undefined;
                role: "user" | string;
                kind: "a" | "b";
            }
        "#;
        let code = bound(src);
        for stated in [
            "pub fn new(name: &str, role: &str, kind: AOrB) -> P",
            "inner.set_role(role);",
            "inner.set_kind(kind);",
            "pub fn maybe(self, val: &str) -> Self",
        ] {
            assert!(code.contains(stated), "{stated}\n{code}");
        }
        assert!(!code.contains("fn role(self"), "{code}");
    }

    #[test]
    fn a_factory_fills_a_constant_and_a_field_without_a_setter() {
        // `@js(object = { kind = "a", id = id }) new a(id: str)`: the
        // public setter of `kind` takes its enum, and `id` has none.
        let src = r#"
            type Code = 200 | 404;
            type Shape =
                | { kind: "a"; readonly id: string; code: Code }
                | { kind: "b"; size: number; code: Code };
        "#;
        for code in [bound(src), bound_mono(src)] {
            for stated in [
                "pub fn set_kind(this: &Shape, val: AOrB);",
                "fn __set_kind_str(this: &Shape, val: &str);",
                r#"inner.__set_kind_str("a");"#,
                "inner.set_id(id);",
                "inner.set_code(code);",
                "pub fn set_code(this: &Shape, val: Code);",
                "code: Code) -> Shape",
            ] {
                assert!(code.contains(stated), "{stated}\n{code}");
            }
            assert!(code.contains("pub fn new_a(id: "), "{code}");
            assert!(
                code.contains("pub fn new_b(size: f64, code: Code) -> Shape"),
                "{code}"
            );
            assert!(!code.contains("pub fn set_id("), "{code}");
            assert!(!code.contains("fn id(self"), "{code}");
        }
    }

    #[test]
    fn a_setter_takes_a_literal_its_getters_enum_widens_as_its_primitive() {
        // `set otherP()` and `set other1()`, read as `enum L { P, F64(f64) }`.
        let src = r#"
            type L = "p" | 1;
            interface X { other: L }
            declare class K { static set only(v: 1 | "a"); }
        "#;
        let code = bound(src);
        for stated in [
            "pub fn set_other(this: &X, val: L);",
            "pub fn set_other_with_f64(this: &X, val: f64);",
            "pub fn set_only(val: AOrF64);",
            "pub fn set_only_with_f64(val: f64);",
            "pub fn new() -> X",
            "pub fn other(self, val: L) -> Self",
        ] {
            assert!(code.contains(stated), "{stated}\n{code}");
        }
    }

    #[test]
    fn a_setter_takes_the_enum_its_enums_alias_extends() {
        // `set code(value: Code2 | "T1")`, where `type Code2 = Code | "CC"`.
        let src = r#"
            type Code = "AA" | "BB";
            type Code2 = Code | "CC";
            interface W { code: Code2 | "T1" }
        "#;
        let code = bound(src);
        for stated in [
            "pub fn set_code(this: &W, val: Code2OrT1);",
            "pub fn set_code_with_code(this: &W, val: Code);",
            "pub fn new(code: Code2OrT1) -> W",
            "pub fn new_with_code(code: Code) -> W",
        ] {
            assert!(code.contains(stated), "{stated}\n{code}");
        }
        assert!(!code.contains("&JsValue"), "{code}");
        assert!(!code.contains("fn new_aa"), "{code}");
    }

    /// The public bindings of the callable `name`, but its `try_` forms.
    fn bindings<'a>(code: &'a str, name: &str) -> Vec<&'a str> {
        code.lines()
            .filter_map(|l| l.trim().strip_prefix("pub fn "))
            .filter_map(|l| l.split_once('(').map(|(f, _)| f))
            .filter(|f| *f == name || f.starts_with(&format!("{name}_with_")))
            .collect()
    }

    #[test]
    fn a_payload_enum_parameter_binds_as_the_ir_flags_it() {
        // `Big` and `Nested` are `union` in the IR, by their `bigint` and
        // alias arms, though the parse takes each as one enum.
        let src = r#"
            declare class Blob {}
            interface Fields { a?: number }
            type Whole = Blob | Fields | string;
            type Big = bigint | string;
            type Nested = Whole | number;
            declare function whole(x: Whole): void;
            declare function held(x: Whole | Blob): void;
            declare function big(x: Big): void;
            declare function beside(x: Big | Blob): void;
            declare function nullable(x: Big | null): void;
            declare function later(x: Big | undefined, y: string): void;
            declare function nested(x: Nested | null): void;
        "#;
        let code = bound(src);
        assert_eq!(bindings(&code, "whole"), ["whole"]);
        // An arm the alias holds is no binding of its own.
        assert_eq!(bindings(&code, "held"), ["held"]);
        for whole in ["whole", "held"] {
            let taken = format!("pub fn {whole}(x: impl ::core::convert::Into<Whole>)");
            assert!(code.contains(&taken), "{code}");
        }
        assert_eq!(bindings(&code, "big"), ["big", "big_with_str"]);
        assert_eq!(
            bindings(&code, "beside"),
            ["beside", "beside_with_str", "beside_with_blob"]
        );
        assert_eq!(
            bindings(&code, "nullable"),
            ["nullable", "nullable_with_str", "nullable_with_null"]
        );
        assert_eq!(bindings(&code, "later"), ["later", "later_with_str"]);
        assert!(
            code.contains("pub fn later(x: Option<&BigInt>, y: &str)"),
            "{code}"
        );
        // An arm that is an alias's enum takes it whole.
        assert_eq!(
            bindings(&code, "nested"),
            ["nested", "nested_with_f64", "nested_with_null"]
        );
        assert!(
            code.contains("pub fn nested(x: impl ::core::convert::Into<Whole>)"),
            "{code}"
        );
        assert!(!code.contains("Into<Big>") && !code.contains("Into<Nested>"));
    }

    #[test]
    fn a_parameter_binds_by_its_flag_where_the_parse_reads_otherwise() {
        // The parse takes a recursive alias beside another arm as one
        // type.
        let src = r#"
            declare class Blob {}
            type Rec = string | Rec[];
            declare function rec(x: Rec | Blob): void;
        "#;
        let code = bound(src);
        assert_eq!(
            bindings(&code, "rec"),
            ["rec", "rec_with_slice", "rec_with_blob"]
        );
    }

    #[test]
    fn a_generic_alias_of_a_union_binds_per_arm() {
        // The IR takes each whole, as the enum of its arms; Rust has no
        // enum for a generic alias, and takes any other by its own.
        let src = r#"
            interface Fields { a?: number }
            interface More { b?: number }
            type Wrapped<T = Fields> = T | More;
            type Inter = (Fields & More) | string;
            declare function wrapped(x: Wrapped): void;
            declare function inter(x: Inter): void;
            declare function later(x: Wrapped | undefined, y: string): void;
        "#;
        let (plain, mono) = (bound(src), bound_mono(src));
        let whole = "pub fn inter(x: impl ::core::convert::Into<Inter>)";
        assert!(plain.contains(whole), "{plain}");
        assert!(mono.contains("pub fn inter(x: impl Inter)"), "{mono}");
        for code in [plain, mono] {
            assert_eq!(bindings(&code, "wrapped"), ["wrapped", "wrapped_with_more"]);
            assert!(code.contains("pub fn wrapped(x: &Fields)"), "{code}");
            assert!(
                code.contains("pub fn wrapped_with_more(x: &More)"),
                "{code}"
            );
            assert!(
                code.contains("pub fn later(x: Option<&Fields>, y: "),
                "{code}"
            );
            assert!(code.contains("pub fn later_with_more("), "{code}");
        }
    }

    #[test]
    fn an_omittable_argument_is_named_as_the_one_given() {
        // `target` is `str?` where `features` follows it and `str` where
        // it is last: one parameter, named by name, and the dictionary by
        // its parameter's.
        let src = r#"
            declare class Url {}
            interface Init { a?: number }
            declare function open(url?: string | Url, target?: string, features?: string): void;
            declare function exec(input?: string | Init, base?: string): void;
        "#;
        let code = bound(src);
        assert_eq!(
            bindings(&code, "open"),
            [
                "open",
                "open_with_str",
                "open_with_url",
                "open_with_str_and_target",
                "open_with_url_and_target",
                "open_with_str_and_target_and_features",
                "open_with_url_and_target_and_features",
            ]
        );
        assert_eq!(
            bindings(&code, "exec"),
            [
                "exec",
                "exec_with_str",
                "exec_with_input",
                "exec_with_str_and_base",
                "exec_with_input_and_base",
            ]
        );
    }
}
