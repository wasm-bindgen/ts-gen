//! Evaluate type-level TypeScript once every file is parsed.
//!
//! `keyof`, indexed access, mapped types and the object and union utilities
//! (`Partial`, `Pick`, `Omit`, `Exclude`, …) describe a type in terms of
//! others, so they have no lowering of their own: a generator computes them
//! or erases them. Computing one needs every declaration it reaches
//! populated, merged and cross-file ones included, so this runs over the IR
//! after population, like `enums`, and rewrites each type in place:
//!
//! * a string-literal result named by a reference (`Exclude<Unit, "hour">`,
//!   `PluralizeUnit<TimeUnit>`) becomes a string enum of that spelling;
//! * an object result (`Partial<Options>`, a mapped type) becomes a
//!   dictionary interface;
//! * a utility or generic alias in an interface's `extends`, which has no
//!   parent to `Deref` to, flattens into the interface's own members;
//! * an alias whose target is one of these is promoted to the result under
//!   its own name.
//!
//! A generic alias is instantiated only when its target needs evaluation;
//! otherwise `Foo<Bar>` stays a Rust generic alias. A type parameter met
//! outside the scope of the type being rewritten is read at its bound, so
//! `PluralizeUnit<Units>` inside `RoundingOptions<Units extends DateUnit |
//! TimeUnit>` is every unit: Rust can't vary an enum per instantiation.
//! Anything that can't be evaluated keeps the lowering it had before, with
//! a warning.

use std::borrow::Cow;
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use crate::context::{GlobalContext, TypeId};
use crate::ir::{
    EnumSource, GetterMember, InterfaceDecl, MappedType, Member, Modifier, Module, Param,
    SetterMember, StringEnumDecl, StringEnumVariant, Throws, TypeAliasDecl, TypeDeclaration,
    TypeKind, TypeParam, TypeRef,
};
use crate::parse::classify::classify_interface;
use crate::parse::scope::{Binding, ScopeId};
use crate::parse::types::{primitive, simplify_intersection};
use crate::util::diagnostics::DiagnosticCollector;
use crate::util::naming::{
    dedup_names, owned, spelling_pascal, to_enum_variant, to_pascal_case, Used,
};

pub(crate) fn evaluate_types(gctx: &mut GlobalContext, module: &mut Module) {
    let listed: HashSet<TypeId> = module
        .types
        .iter()
        .copied()
        .chain(gctx.listed_types())
        .filter(|id| !gctx.builtin_type_ids.contains(id))
        .collect();
    // Aliases first, so one promoted to an enum or dictionary claims its own
    // name before an instantiation elsewhere evaluates to the same type.
    let mut ids: Vec<TypeId> = listed.iter().copied().collect();
    ids.sort_by_key(|id| {
        (
            !matches!(gctx.get_type(*id).kind, TypeKind::TypeAlias(_)),
            id.index(),
        )
    });

    let mut params_of: HashMap<ScopeId, Vec<TypeParam>> = HashMap::new();
    let mut holders = HashMap::new();
    let mut names = Vec::new();
    for (id, decl) in gctx.iter_types() {
        names.extend(super::binding_name(&decl.kind));
        match &decl.kind {
            TypeKind::Class(c) => holders.insert(c.body_scope, id),
            TypeKind::Interface(i) => holders.insert(i.body_scope, id),
            _ => None,
        };
        let (scope, params): (ScopeId, &[TypeParam]) = match &decl.kind {
            TypeKind::Class(c) => (c.body_scope, &c.type_params),
            TypeKind::Interface(i) => (i.body_scope, &i.type_params),
            TypeKind::DiscriminatedUnion(d) => (d.body_scope, &d.type_params),
            TypeKind::TypeAlias(a) => (a.body_scope, &a.type_params),
            TypeKind::Function(f) => (f.body_scope, &f.type_params),
            _ => continue,
        };
        params_of.insert(scope, params.to_vec());
        let members = match &decl.kind {
            TypeKind::Class(c) => &c.members,
            TypeKind::Interface(i) => &i.members,
            _ => continue,
        };
        for m in members {
            match m {
                Member::Method(m) => {
                    params_of.insert(m.body_scope, m.type_params.clone());
                }
                Member::StaticMethod(m) => {
                    params_of.insert(m.body_scope, m.type_params.clone());
                }
                _ => {}
            }
        }
    }
    let namespace_of: HashMap<ScopeId, TypeId> = gctx
        .iter_types()
        .filter_map(|(id, decl)| match &decl.kind {
            TypeKind::Namespace(ns) => Some((ns.child_scope, id)),
            _ => None,
        })
        .collect();

    let diag = std::mem::take(&mut gctx.diagnostics);
    let (rewritten, synths, diag, projections, keyed) = {
        let mut eval = Eval {
            gctx,
            params_of,
            holders,
            projections: HashMap::new(),
            needs: HashMap::new(),
            synths: Vec::new(),
            named: HashSet::new(),
            rewrites: &listed,
            enum_names: HashMap::new(),
            dict_names: HashMap::new(),
            done: HashMap::new(),
            used: Used::from_iter(names),
            short: RefCell::new(HashMap::new()),
            diag,
            depth: 0,
            owner: None,
            said: None,
            keyed: Vec::new(),
        };
        let mut rewritten = Vec::new();
        for id in ids {
            let decl = eval.gctx.get_type(id);
            if is_plain_alias(&decl.kind) {
                let kind = eval.evaluated(id).into_owned();
                rewritten.push((id, kind));
                continue;
            }
            let place = Placement {
                anchor: id,
                scope: decl.scope_id,
            };
            let mut kind = decl.kind.clone();
            let changed = eval.rewrite_kind(&mut kind, place);
            // Asked of each generic alias here, in declaration order: what
            // a cycle of aliases answers depends on where it's entered.
            if matches!(&kind, TypeKind::TypeAlias(a) if !a.type_params.is_empty()) {
                eval.alias_needs_eval(id);
            }
            if changed {
                rewritten.push((id, kind));
            }
        }
        (
            rewritten,
            eval.named_synths(),
            eval.diag,
            eval.projections,
            eval.keyed,
        )
    };
    for ((scope, position), ty) in keyed {
        gctx.scopes.note_keyed(scope, position, ty);
    }
    gctx.diagnostics = diag;
    gctx.projections.extend(projections);

    for (id, kind) in rewritten {
        gctx.get_type_mut(id).kind = kind;
    }
    for synth in synths {
        let anchor = gctx.get_type(synth.place.anchor);
        let module_context = anchor.module_context.clone();
        let anchor_name = super::binding_name(&anchor.kind);
        // A namespace's members are declared in its block scope and listed
        // under the scope its blocks share.
        let listing = super::binding_scope(gctx, anchor);
        let scope = synth.place.scope;
        // A result is `What `f` returns.`, as a union's enum of one says.
        let doc = synth
            .said
            .as_ref()
            .map(|said| match (&synth.kind, said.strip_prefix("what ")) {
                (_, Some(rest)) => format!("What {rest}."),
                (SynthKind::Enum(_), None) => format!("The values of {said}."),
                (SynthKind::Dict { .. }, None) => format!("The type of {said}."),
            });
        let kind = match synth.kind {
            SynthKind::Enum(literals) => {
                TypeKind::StringEnum(string_enum(&synth.name, &literals, EnumSource::Evaluated))
            }
            SynthKind::Dict { props, type_params } => {
                let body_scope = gctx.scopes.create_child(scope);
                for p in &type_params {
                    gctx.scopes
                        .get_mut(body_scope)
                        .insert_type_param(p.name.clone());
                }
                let members = props_to_members(&props, body_scope);
                TypeKind::Interface(InterfaceDecl {
                    classification: classify_interface(&members),
                    name: synth.name.clone(),
                    js_name: synth.name.clone(),
                    type_params,
                    extends: Vec::new(),
                    members,
                    construct: Vec::new(),
                    call: Vec::new(),
                    body_scope,
                })
            }
        };
        let id = gctx.insert_type(TypeDeclaration {
            kind,
            module_context,
            doc,
            scope_id: scope,
        });
        gctx.evaluated_type_ids.insert(id);
        gctx.scopes.insert(scope, synth.name.clone(), id);
        gctx.declare(scope, &synth.name, id);
        let exports = gctx.scopes.get(scope).exports.unwrap_or(scope);
        if anchor_name.is_some_and(|name| gctx.exports.local_name(exports, &name).is_some()) {
            gctx.exports.insert(exports, &synth.name, &synth.name);
        }
        // An `export =` namespace's members are listed in the module it is.
        if module.types.contains(&synth.place.anchor) {
            module.types.push(id);
        } else if let Some(&ns) = namespace_of.get(&listing) {
            if let TypeKind::Namespace(ns) = &mut gctx.get_type_mut(ns).kind {
                ns.declarations.push(id);
            }
        } else if !gctx.list_in_module_of(synth.place.anchor, id) {
            module.types.push(id);
        }
    }
}

/// The utilities with an evaluation. The rest of TypeScript's
/// (`ReturnType`, `Awaited`, …) approximate to their first argument at
/// parse time.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Utility {
    Partial,
    Required,
    Readonly,
    Pick,
    Omit,
    Exclude,
    Extract,
    NonNullable,
}

/// Whether `name` is a utility type of TypeScript's with an evaluation.
pub(crate) fn is_utility(name: &str) -> bool {
    Utility::parse(name).is_some()
}

impl Utility {
    fn parse(name: &str) -> Option<Self> {
        Some(match name {
            "Partial" => Self::Partial,
            "Required" => Self::Required,
            "Readonly" => Self::Readonly,
            "Pick" => Self::Pick,
            "Omit" => Self::Omit,
            "Exclude" => Self::Exclude,
            "Extract" => Self::Extract,
            "NonNullable" => Self::NonNullable,
            _ => return None,
        })
    }

    fn is_object(self) -> bool {
        matches!(
            self,
            Self::Partial | Self::Required | Self::Readonly | Self::Pick | Self::Omit
        )
    }
}

/// The name a dictionary was given.
struct DictName {
    anchor: TypeId,
    /// The name asked for, which a number may follow in `name`.
    asked: String,
    name: String,
    /// Whether it names an evaluation, a utility's or a mapped type's
    /// result, and not an inline object type as written.
    evaluation: bool,
}

/// Where a synthesised declaration goes: beside the declaration being
/// rewritten, in its scope, so the rewritten type resolves it.
#[derive(Clone, Copy)]
struct Placement {
    anchor: TypeId,
    scope: ScopeId,
}

enum SynthKind {
    Enum(Vec<String>),
    /// A dictionary is generic over the type parameters its members
    /// capture from the use site.
    Dict {
        props: Vec<Prop>,
        type_params: Vec<TypeParam>,
    },
}

struct Synth {
    name: String,
    place: Placement,
    kind: SynthKind,
    /// Where the type it names is written, for its doc.
    said: Option<String>,
}

/// A type parameter bound to an argument, with the scope and environment
/// the argument is written in, since a `TypeRef` carries neither.
struct Bound {
    name: String,
    ty: TypeRef,
    scope: ScopeId,
    env: Env,
}

#[derive(Clone, Default)]
struct Env(Option<Rc<(Bound, Env)>>);

impl Env {
    fn bind(&self, name: String, ty: TypeRef, scope: ScopeId, env: Env) -> Env {
        Env(Some(Rc::new((
            Bound {
                name,
                ty,
                scope,
                env,
            },
            self.clone(),
        ))))
    }

    fn get(&self, name: &str) -> Option<&Bound> {
        let mut env = self;
        while let Some(node) = &env.0 {
            if node.0.name == name {
                return Some(&node.0);
            }
            env = &node.1;
        }
        None
    }
}

/// A property of an evaluated object type, typed in the destination scope.
#[derive(Clone, Debug, PartialEq)]
struct Prop {
    js_name: String,
    type_ref: TypeRef,
    optional: bool,
    readonly: bool,
    doc: Option<String>,
    /// A method: its name is a key, but it has no property type.
    method: bool,
}

struct Eval<'g> {
    gctx: &'g GlobalContext,
    /// Each body scope's type parameters, for a parameter's bound.
    params_of: HashMap<ScopeId, Vec<TypeParam>>,
    /// The class or interface of each body scope, whose literal-only
    /// parameters' projections are kept.
    holders: HashMap<ScopeId, TypeId>,
    projections: HashMap<(ScopeId, String), crate::context::Projection>,
    /// Whether an alias's target needs evaluation; `None` while computing.
    needs: HashMap<TypeId, Option<bool>>,
    synths: Vec<Synth>,
    /// The names the rewritten declarations refer to. A synthesised
    /// declaration is declared for one of them, or for another that is.
    named: HashSet<String>,
    /// The declarations this pass rewrites.
    rewrites: &'g HashSet<TypeId>,
    enum_names: HashMap<(ScopeId, Vec<String>), String>,
    /// Each dictionary's names by scope and shape, in the order given. A
    /// name is reused by another use asking for it: an evaluation's is its
    /// spelling, so `Pick<Kv, "id">` and `Pick<Queue, "id">` are a
    /// dictionary each. An inline object type is named for where it's
    /// written, so its anchor's other inline uses share it too, and
    /// `{ id: string }` under two unrelated anchors is a dictionary for each.
    dict_names: HashMap<(ScopeId, DictKey), Vec<DictName>>,
    /// Non-generic aliases rewritten so far. One is evaluated when first
    /// used, so a utility over an alias reads its result, not its target.
    done: HashMap<TypeId, TypeKind>,
    used: Used,
    /// Each short instance name given, by the instantiation it names.
    short: RefCell<HashMap<String, String>>,
    diag: DiagnosticCollector,
    depth: u32,
    /// The declaration a shape is reading, whose name prefixes the names
    /// of its inline types, as its own rewrite names them.
    owner: Option<String>,
    /// Where the type being read is written, in its JS names, as prose:
    /// `` `Owner.prop` ``, `` the `p` argument of `Owner.method` ``,
    /// `` what `f` returns ``. A
    /// declaration made up of it says so in its doc.
    said: Option<String>,
    /// The types as written that index by a key parameter
    /// ([`crate::parse::scope::ScopeArena::keyed`]).
    keyed: Vec<((ScopeId, usize), TypeRef)>,
}

const MAX_DEPTH: u32 = 64;
/// The most literals a template evaluates to before it reads as `string`.
const MAX_TEMPLATE: usize = 256;

impl<'g> Eval<'g> {
    /// The kind of `id`, a non-generic alias's rewritten on demand.
    fn evaluated(&mut self, id: TypeId) -> Cow<'g, TypeKind> {
        if let Some(kind) = self.done.get(&id) {
            return Cow::Owned(kind.clone());
        }
        let decl = self.gctx.get_type(id);
        if !is_plain_alias(&decl.kind) {
            return Cow::Borrowed(&decl.kind);
        }
        // A cycle reads the target as written.
        self.done.insert(id, decl.kind.clone());
        let place = Placement {
            anchor: id,
            scope: decl.scope_id,
        };
        let mut kind = decl.kind.clone();
        let depth = std::mem::replace(&mut self.depth, 0);
        self.rewrite_kind(&mut kind, place);
        self.depth = depth;
        self.done.insert(id, kind.clone());
        Cow::Owned(kind)
    }

    /// Rewrite every type in `kind`; whether anything changed.
    fn rewrite_kind(&mut self, kind: &mut TypeKind, place: Placement) -> bool {
        let before = format!("{kind:?}");
        match kind {
            TypeKind::TypeAlias(alias) => {
                if let Some(promoted) = self.rewrite_alias(alias, place) {
                    *kind = promoted;
                }
            }
            TypeKind::Interface(iface) => {
                let name = iface.name.clone();
                let body_scope = iface.body_scope;
                self.rewrite_type_params(&mut iface.type_params, body_scope, &name, place);
                self.rewrite_members(&mut iface.members, &name, place);
                for c in &mut iface.construct {
                    let scope = c.scope;
                    let of = format!("new {name}");
                    self.rewrite_params(&mut c.params, scope, &name, &of, place);
                }
                self.flatten_heritage(iface, place);
            }
            TypeKind::Class(class) => {
                let name = class.name.clone();
                let body_scope = class.body_scope;
                self.rewrite_type_params(&mut class.type_params, body_scope, &name, place);
                self.rewrite_members(&mut class.members, &name, place);
            }
            TypeKind::DiscriminatedUnion(du) => {
                let name = du.name.clone();
                let body_scope = du.body_scope;
                self.rewrite_type_params(&mut du.type_params, body_scope, &name, place);
                self.rewrite_members(&mut du.members, &name, place);
                for branch in &mut du.branches {
                    self.rewrite_members(branch, &name, place);
                }
            }
            TypeKind::Function(f) => {
                let name = to_pascal_case(&f.js_name);
                let js = f.js_name.clone();
                let scope = f.body_scope;
                let result = format!("what `{js}` returns");
                self.rewrite_type_params(&mut f.type_params, scope, &name, place);
                self.rewrite_params(&mut f.params, scope, &name, &js, place);
                self.note_keyed(&f.return_type, scope, usize::MAX);
                let hint = format!("{name}Return");
                self.saying(result.clone(), |e| {
                    e.rewrite_type(&mut f.return_type, scope, &hint, place)
                });
                for o in &mut f.overloads {
                    let scope = o.body_scope;
                    self.rewrite_params(&mut o.params, scope, &name, &js, place);
                    self.note_keyed(&o.return_type, scope, usize::MAX);
                    self.saying(result.clone(), |e| {
                        e.rewrite_type(&mut o.return_type, scope, &hint, place)
                    });
                }
            }
            TypeKind::Variable(v) => {
                let name = to_pascal_case(&v.js_name);
                let said = format!("`{}`", v.js_name);
                self.saying(said, |e| {
                    e.rewrite_type(&mut v.type_ref, place.scope, &name, place)
                });
            }
            TypeKind::StringEnum(_)
            | TypeKind::NumericEnum(_)
            | TypeKind::TsEnum(_)
            | TypeKind::Namespace(_) => {}
        }
        format!("{kind:?}") != before
    }

    fn rewrite_type_params(
        &mut self,
        params: &mut [TypeParam],
        scope: ScopeId,
        parent: &str,
        place: Placement,
    ) {
        for p in params {
            let hint = owned(parent, &p.name);
            if let Some(c) = &mut p.constraint {
                self.rewrite_type(c, scope, &hint, place);
            }
            if let Some(d) = &mut p.default {
                self.rewrite_type(d, scope, &hint, place);
            }
        }
    }

    /// The parameters `params` of the callable `of` says.
    fn rewrite_params(
        &mut self,
        params: &mut [Param],
        scope: ScopeId,
        parent: &str,
        of: &str,
        place: Placement,
    ) {
        for (i, p) in params.iter_mut().enumerate() {
            let hint = owned(parent, &p.name);
            self.note_keyed(&p.type_ref, scope, i);
            let said = format!("the `{}` argument of `{of}`", p.name);
            self.saying(said, |e| {
                e.rewrite_type(&mut p.type_ref, scope, &hint, place)
            });
        }
    }

    /// `f` reading a type written where `said` says.
    fn saying<R>(&mut self, said: String, f: impl FnOnce(&mut Self) -> R) -> R {
        let outer = self.said.replace(said);
        let out = f(self);
        self.said = outer;
        out
    }

    fn note_keyed(&mut self, ty: &TypeRef, scope: ScopeId, position: usize) {
        if self.gctx.scopes.indexes_by_key(scope, ty) {
            self.keyed.push(((scope, position), ty.clone()));
        }
    }

    fn rewrite_members(&mut self, members: &mut [Member], parent: &str, place: Placement) {
        for m in members {
            match m {
                Member::Getter(g) => {
                    let hint = owned(parent, &g.js_name);
                    let said = format!("`{parent}.{}`", g.js_name);
                    self.saying(said, |e| {
                        e.rewrite_type(&mut g.type_ref, g.scope, &hint, place)
                    });
                }
                Member::Setter(s) => {
                    let hint = owned(parent, &s.js_name);
                    let said = format!("`{parent}.{}`", s.js_name);
                    self.saying(said, |e| {
                        e.rewrite_type(&mut s.type_ref, s.scope, &hint, place)
                    });
                }
                Member::StaticGetter(g) => {
                    let hint = owned(parent, &g.js_name);
                    let said = format!("`{parent}.{}`", g.js_name);
                    self.saying(said, |e| {
                        e.rewrite_type(&mut g.type_ref, g.scope, &hint, place)
                    });
                }
                Member::StaticSetter(s) => {
                    let hint = owned(parent, &s.js_name);
                    let said = format!("`{parent}.{}`", s.js_name);
                    self.saying(said, |e| {
                        e.rewrite_type(&mut s.type_ref, s.scope, &hint, place)
                    });
                }
                Member::Method(m) => {
                    let name = owned(parent, &m.js_name);
                    let of = format!("{parent}.{}", m.js_name);
                    let scope = m.body_scope;
                    self.rewrite_type_params(&mut m.type_params, scope, &name, place);
                    self.rewrite_params(&mut m.params, scope, &name, &of, place);
                    self.note_keyed(&m.return_type, scope, usize::MAX);
                    let hint = format!("{name}Return");
                    let said = format!("what `{of}` returns");
                    self.saying(said, |e| {
                        e.rewrite_type(&mut m.return_type, scope, &hint, place)
                    });
                }
                Member::StaticMethod(m) => {
                    let name = owned(parent, &m.js_name);
                    let of = format!("{parent}.{}", m.js_name);
                    let scope = m.body_scope;
                    self.rewrite_type_params(&mut m.type_params, scope, &name, place);
                    self.rewrite_params(&mut m.params, scope, &name, &of, place);
                    self.note_keyed(&m.return_type, scope, usize::MAX);
                    let hint = format!("{name}Return");
                    let said = format!("what `{of}` returns");
                    self.saying(said, |e| {
                        e.rewrite_type(&mut m.return_type, scope, &hint, place)
                    });
                }
                Member::Constructor(c) => {
                    let scope = c.scope;
                    let of = format!("new {parent}");
                    self.rewrite_params(&mut c.params, scope, parent, &of, place);
                }
                Member::IndexSignature(ix) => {
                    let scope = ix.scope;
                    self.rewrite_type(&mut ix.key_type, scope, parent, place);
                    self.rewrite_type(&mut ix.value_type, scope, parent, place);
                }
            }
        }
    }

    /// Rewrite one type at a use site. The destination scope is the use
    /// site's own, and a result named by a reference is materialised under
    /// that reference's spelling.
    fn rewrite_type(&mut self, ty: &mut TypeRef, scope: ScopeId, hint: &str, place: Placement) {
        if !self.needs_eval(ty, scope) {
            return;
        }
        self.depth = 0;
        match self.eval_named(ty, scope, &Env::default(), scope, hint, place) {
            Some(result) => {
                self.name(&result);
                *ty = result;
            }
            None => {
                let approx = fallback(ty);
                if let Some(why) = not_evaluated(ty, &approx) {
                    self.diag.warn(why);
                }
                *ty = approx;
            }
        }
    }

    /// Evaluate a type at a use site. Only a reference, `keyof` or indexed
    /// access (`undefined` aside) names its result, under its own spelling;
    /// an inline union of literals stays inline for codegen's own
    /// `<Field>Kind` synthesis.
    fn eval_named(
        &mut self,
        ty: &TypeRef,
        scope: ScopeId,
        env: &Env,
        dest: ScopeId,
        hint: &str,
        place: Placement,
    ) -> Option<TypeRef> {
        let value = match ty.split_empties() {
            Some((value, _)) => value,
            None => ty.clone(),
        };
        let named = matches!(
            value,
            TypeRef::Reference { .. } | TypeRef::KeyOf(_) | TypeRef::IndexedAccess(..)
        );
        let hint = if named {
            self.spell_at(&value, scope, env, dest)
        } else {
            hint.to_string()
        };
        let result = self.eval(ty, scope, env, dest, &hint, place)?;
        Some(if named {
            self.materialize(result, &hint, dest, place)
        } else {
            result
        })
    }

    /// Rewrite an alias's target; an alias to an evaluated object or
    /// string-literal type is promoted to the declaration itself. A generic
    /// alias evaluates at its parameters' bounds, which is the one type its
    /// instantiations share, or else stays as written.
    fn rewrite_alias(&mut self, alias: &mut TypeAliasDecl, place: Placement) -> Option<TypeKind> {
        let scope = alias.body_scope;
        if !self.needs_eval(&alias.target, scope) {
            return None;
        }
        let mut env = Env::default();
        for p in &alias.type_params {
            let Some(bound) = &p.constraint else {
                alias.target = fallback(&alias.target);
                return None;
            };
            env = env.bind(p.name.clone(), bound.clone(), scope, Env::default());
        }
        self.depth = 0;
        if let Some(props) = self.shape(&alias.target, scope, &env, scope, place) {
            if props.iter().any(|p| p.method) {
                return None;
            }
            self.dict_names
                .entry((place.scope, dict_key(&props)))
                .or_default()
                .push(DictName {
                    anchor: place.anchor,
                    asked: alias.name.clone(),
                    name: alias.name.clone(),
                    evaluation: true,
                });
            props.iter().for_each(|p| self.name(&p.type_ref));
            let members = props_to_members(&props, scope);
            return Some(TypeKind::Interface(InterfaceDecl {
                classification: classify_interface(&members),
                name: alias.name.clone(),
                js_name: alias.name.clone(),
                type_params: Vec::new(),
                extends: Vec::new(),
                members,
                construct: Vec::new(),
                call: Vec::new(),
                body_scope: scope,
            }));
        }
        self.depth = 0;
        let Some(result) = self.eval(&alias.target, scope, &env, scope, &alias.name, place) else {
            // A generic alias evaluates at each instantiation; its own
            // declaration erasing is expected and codegen reports it.
            let approx = fallback(&alias.target);
            if alias.type_params.is_empty() {
                if let Some(why) = not_evaluated(&alias.target, &approx) {
                    self.diag.warn(why);
                }
            }
            alias.target = approx;
            return None;
        };
        if let Some(literals) = self
            .string_literals(&result, scope)
            .filter(|literals| !literals.is_empty())
        {
            self.enum_names
                .insert((place.scope, literals.clone()), alias.name.clone());
            let e = string_enum(&alias.name, &literals, EnumSource::Alias);
            return Some(TypeKind::StringEnum(e));
        }
        if alias.type_params.is_empty() {
            alias.target = self.materialize(result, &alias.name.clone(), scope, place);
            self.name(&alias.target);
        }
        None
    }

    /// Replace the `extends` parents that can't be a wasm-bindgen parent, a
    /// utility or an instantiated generic alias, with their members.
    fn flatten_heritage(&mut self, iface: &mut InterfaceDecl, place: Placement) {
        let body_scope = iface.body_scope;
        let mut flattened: Vec<Prop> = Vec::new();
        let mut kept = Vec::new();
        for heritage in std::mem::take(&mut iface.extends) {
            if !self.flattens(&heritage.type_ref, heritage.scope) {
                kept.push(heritage);
                continue;
            }
            self.depth = 0;
            match self.shape(
                &heritage.type_ref,
                heritage.scope,
                &Env::default(),
                body_scope,
                place,
            ) {
                Some(props) => flattened.extend(props),
                None => {
                    self.diag.warn(format!(
                        "`{}` in the extends of `{}` could not be evaluated, ignored",
                        heritage.type_ref.format_ts(),
                        iface.name
                    ));
                }
            }
        }
        iface.extends = kept;
        if flattened.is_empty() {
            return;
        }
        let mut seen: HashSet<String> = iface
            .members
            .iter()
            .filter_map(|m| match m {
                Member::Getter(g) => Some(g.js_name.clone()),
                Member::Setter(s) => Some(s.js_name.clone()),
                Member::Method(m) => Some(m.js_name.clone()),
                _ => None,
            })
            .collect();
        if flattened
            .iter()
            .any(|p| p.method && !seen.contains(&p.js_name))
        {
            self.diag.warn(format!(
                "methods inherited by `{}` through a utility type are dropped",
                iface.name
            ));
        }
        flattened.retain(|p| !p.method);
        // Own members win, then the first parent to name a property:
        // `Pick<V, "id">` and `Omit<V, "values">` both carry `id`.
        flattened.retain(|p| seen.insert(p.js_name.clone()));
        flattened.iter().for_each(|p| self.name(&p.type_ref));
        iface
            .members
            .extend(props_to_members(&flattened, body_scope));
        iface.classification = classify_interface(&iface.members);
    }

    /// Whether an `extends` parent flattens: a utility, or a generic alias
    /// whose target needs evaluation. A non-generic alias is promoted in
    /// place and stays a parent.
    fn flattens(&mut self, ty: &TypeRef, scope: ScopeId) -> bool {
        let TypeRef::Reference { segments, .. } = ty else {
            return false;
        };
        if segments.len() != 1 {
            return false;
        }
        match self.gctx.scopes.resolve_binding(scope, &segments[0]) {
            None => Utility::parse(&segments[0]).is_some(),
            Some(Binding::Declared(id)) => match &self.gctx.get_type(id).kind {
                TypeKind::TypeAlias(a) => !a.type_params.is_empty() && self.alias_needs_eval(id),
                _ => false,
            },
            Some(Binding::TypeParam | Binding::Erased(_)) => false,
        }
    }

    fn needs_eval(&mut self, ty: &TypeRef, scope: ScopeId) -> bool {
        match ty {
            TypeRef::KeyOf(_)
            | TypeRef::IndexedAccess(..)
            | TypeRef::Mapped(_)
            | TypeRef::ObjectLiteral(_)
            | TypeRef::Template { .. } => true,
            TypeRef::Array(e) => self.needs_eval(e, scope),
            TypeRef::Union(u) => u.members().iter().any(|m| self.needs_eval(m, scope)),
            TypeRef::Intersection(v) | TypeRef::Tuple(v) => {
                v.iter().any(|m| self.needs_eval(m, scope))
            }
            TypeRef::Function(sig) => {
                sig.params
                    .iter()
                    .any(|p| self.needs_eval(&p.type_ref, scope))
                    || self.needs_eval(&sig.return_type, scope)
            }
            TypeRef::Reference {
                segments,
                generic_args,
            } => {
                if generic_args.iter().any(|a| self.needs_eval(a, scope)) {
                    return true;
                }
                if segments.len() != 1 {
                    return false;
                }
                match self.gctx.scopes.resolve_binding(scope, &segments[0]) {
                    None => Utility::parse(&segments[0]).is_some(),
                    Some(Binding::Declared(id)) => match &self.gctx.get_type(id).kind {
                        TypeKind::TypeAlias(a) => {
                            !a.type_params.is_empty() && self.alias_needs_eval(id)
                        }
                        _ => false,
                    },
                    Some(Binding::TypeParam | Binding::Erased(_)) => false,
                }
            }
            _ => false,
        }
    }

    fn alias_needs_eval(&mut self, id: TypeId) -> bool {
        match self.needs.get(&id) {
            Some(Some(known)) => return *known,
            // A cycle through aliases is not a valid type.
            Some(None) => return false,
            None => {}
        }
        self.needs.insert(id, None);
        let needs = match &self.gctx.get_type(id).kind {
            TypeKind::TypeAlias(a) => {
                let target = a.target.clone();
                self.needs_eval(&target, a.body_scope)
            }
            _ => false,
        };
        self.needs.insert(id, Some(needs));
        needs
    }

    /// Evaluate `ty`, written in `scope` under `env`, to a type whose names
    /// resolve in `dest`. `None` when some part can't be evaluated.
    fn eval(
        &mut self,
        ty: &TypeRef,
        scope: ScopeId,
        env: &Env,
        dest: ScopeId,
        hint: &str,
        place: Placement,
    ) -> Option<TypeRef> {
        if self.depth > MAX_DEPTH {
            return None;
        }
        self.depth += 1;
        let result = self.eval_inner(ty, scope, env, dest, hint, place);
        self.depth -= 1;
        result
    }

    fn eval_inner(
        &mut self,
        ty: &TypeRef,
        scope: ScopeId,
        env: &Env,
        dest: ScopeId,
        hint: &str,
        place: Placement,
    ) -> Option<TypeRef> {
        Some(match ty {
            TypeRef::Array(e) => {
                let hint = self.part_hint(hint, "Item");
                TypeRef::Array(Box::new(self.eval(e, scope, env, dest, &hint, place)?))
            }
            TypeRef::Union(u) => {
                let objects = u
                    .members()
                    .iter()
                    .filter(|m| matches!(m, TypeRef::ObjectLiteral(_)))
                    .count();
                let arm = |this: &Self, props: &[crate::ir::ObjectProp]| match objects {
                    1 => this.part_hint(hint, "Object"),
                    _ => own_prop(props, u.members())
                        .map_or_else(|| hint.to_string(), |p| owned(hint, p)),
                };
                let shapes = objects
                    + u.members()
                        .iter()
                        .filter(|m| matches!(m, TypeRef::Mapped(_)))
                        .count();
                let members = u
                    .members()
                    .iter()
                    .map(|m| match m {
                        TypeRef::ObjectLiteral(props) => {
                            let hint = arm(self, props);
                            self.eval(m, scope, env, dest, &hint, place)
                        }
                        // One of several object arms keyed by an alias,
                        // `{ [Op in FilterOp]?: V }`, is a map by it.
                        TypeRef::Mapped(mt) if shapes > 1 => {
                            let hint = match &mt.keys {
                                TypeRef::Reference {
                                    segments,
                                    generic_args,
                                } if segments.len() == 1 && generic_args.is_empty() => {
                                    owned(&segments[0], "Map")
                                }
                                _ => hint.to_string(),
                            };
                            self.eval(m, scope, env, dest, &hint, place)
                        }
                        _ => self.eval(m, scope, env, dest, hint, place),
                    })
                    .collect::<Option<Vec<_>>>()?;
                self.literal_union(members, dest)
            }
            // An inline object type beside an alias of a primitive only
            // brands it (`Str & { extra: string }`).
            TypeRef::Intersection(v) => {
                let branded = v.iter().any(|m| self.primitive_alias(m, scope, 0));
                if branded {
                    crate::parse::types::warn_branded(v, &mut self.diag);
                }
                let parts = v
                    .iter()
                    .map(|m| match m {
                        TypeRef::ObjectLiteral(_) if branded => Some(TypeRef::Object),
                        m => self.eval(m, scope, env, dest, hint, place),
                    })
                    .collect::<Option<Vec<_>>>()?;
                simplify_intersection(parts)
            }
            TypeRef::Tuple(v) => TypeRef::Tuple(
                v.iter()
                    .map(|m| self.eval(m, scope, env, dest, hint, place))
                    .collect::<Option<Vec<_>>>()?,
            ),
            TypeRef::Function(sig) => {
                let mut sig = sig.clone();
                for p in &mut sig.params {
                    p.type_ref = self.eval(&p.type_ref, scope, env, dest, hint, place)?;
                }
                sig.return_type =
                    Box::new(self.eval(&sig.return_type, scope, env, dest, hint, place)?);
                TypeRef::Function(sig)
            }
            TypeRef::Reference {
                segments,
                generic_args,
            } => return self.eval_reference(segments, generic_args, scope, env, dest, hint, place),
            // Over literals a template is each concatenation; over anything
            // else, any string.
            TypeRef::Template { quasis, types } => {
                let mut out = vec![quasis[0].clone()];
                for (t, after) in types.iter().zip(&quasis[1..]) {
                    let Some(set) = self.literal_set(t, scope, env, dest, place) else {
                        return Some(TypeRef::String);
                    };
                    if out.len() * set.len() > MAX_TEMPLATE {
                        return Some(TypeRef::String);
                    }
                    out = out
                        .iter()
                        .flat_map(|s| set.iter().map(move |l| format!("{s}{l}{after}")))
                        .collect();
                }
                TypeRef::union(out.into_iter().map(TypeRef::StringLiteral))
            }
            TypeRef::KeyOf(t) => {
                let props = self.shape(t, scope, env, dest, place)?;
                TypeRef::union(props.into_iter().map(|p| TypeRef::StringLiteral(p.js_name)))
            }
            TypeRef::IndexedAccess(object, index) => {
                // A type parameter bounded by `Record<K, V>` reads as `V` at
                // any key: `EventMap[Type]` is an `Event`.
                if let TypeRef::Reference {
                    segments,
                    generic_args,
                } = &**object
                {
                    if let ([name], true) = (segments.as_slice(), generic_args.is_empty()) {
                        let owner =
                            (env.get(name).is_none()).then(|| self.param_owner(scope, name));
                        if let Some(owner) = owner.flatten() {
                            return match self.param_bound(owner, name)? {
                                TypeRef::Reference {
                                    segments,
                                    generic_args,
                                } if segments == ["Record"] && generic_args.len() == 2 => self
                                    .eval(
                                        &generic_args[1],
                                        owner,
                                        &Env::default(),
                                        dest,
                                        hint,
                                        place,
                                    ),
                                _ => None,
                            };
                        }
                    }
                }
                // A parameter key, `Type extends keyof M`, reads at its
                // bound's keys: `M[Type]` is any of their values.
                let keys = match self.literal_set(index, scope, env, dest, place) {
                    Some(keys) => keys,
                    None => {
                        let TypeRef::Reference {
                            segments,
                            generic_args,
                        } = &**index
                        else {
                            return None;
                        };
                        let ([name], true) = (segments.as_slice(), generic_args.is_empty()) else {
                            return None;
                        };
                        if env.get(name).is_some() {
                            return None;
                        }
                        let (owner, bound) = match self.param_owner(scope, name) {
                            Some(owner) => (owner, self.param_bound(owner, name)?),
                            None => {
                                let (owner, bound) = self.gctx.scopes.erased_bound(scope, name)?;
                                (owner, bound.clone())
                            }
                        };
                        self.literal_set(&bound, owner, &Env::default(), dest, place)?
                    }
                };
                let props = self.shape(object, scope, env, dest, place)?;
                let mut members = Vec::new();
                for key in keys {
                    let prop = props.iter().find(|p| p.js_name == key)?;
                    if prop.method {
                        return None;
                    }
                    members.push(prop.type_ref.clone());
                    if prop.optional {
                        members.push(TypeRef::Undefined);
                    }
                }
                TypeRef::union(members)
            }
            TypeRef::Mapped(m) => {
                let props = self.mapped_props(m, scope, env, dest, place)?;
                if let Some(source) = self.same_shaped_source(m, &props, scope, env, dest, place) {
                    return Some(source);
                }
                return self.synth_dict(props, hint, true, dest, place);
            }
            // The IR producer names an inline object type as a dictionary.
            TypeRef::ObjectLiteral(props) => {
                let outer = self.said.clone();
                let props = props
                    .iter()
                    .map(|p| {
                        let hint = owned(hint, &p.name);
                        let said = match &outer {
                            Some(outer) => format!("`{}` in {outer}", p.name),
                            None => format!("`{}`", p.name),
                        };
                        let type_ref = self.saying(said, |e| {
                            e.eval(&p.type_ref, scope, env, dest, &hint, place)
                        })?;
                        Some(Prop {
                            js_name: p.name.clone(),
                            type_ref,
                            optional: p.optional,
                            readonly: p.readonly,
                            doc: p.doc.clone(),
                            method: false,
                        })
                    })
                    .collect::<Option<Vec<_>>>()?;
                return self.synth_dict(props, hint, false, dest, place);
            }
            other => other.clone(),
        })
    }

    /// The name a part of a type takes when the whole already holds `hint`
    /// (an alias's own name): `AutoRagListResponse = {…}[]` names its
    /// element `AutoRagListResponseItem`, and the lone object arm of a union
    /// `<Alias>Object`, before any number.
    fn part_hint(&self, hint: &str, part: &str) -> String {
        match self.used.contains(hint) {
            true => owned(hint, part),
            false => hint.to_string(),
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn eval_reference(
        &mut self,
        segments: &[String],
        generic_args: &[TypeRef],
        scope: ScopeId,
        env: &Env,
        dest: ScopeId,
        hint: &str,
        place: Placement,
    ) -> Option<TypeRef> {
        let eval_args = |this: &mut Self| {
            generic_args
                .iter()
                .map(|a| this.eval(a, scope, env, dest, hint, place))
                .collect::<Option<Vec<_>>>()
        };
        if segments.len() != 1 {
            let path = segments.join(".");
            let from = self.gctx.resolve_path(scope, &path);
            if from.is_some() && from != self.gctx.resolve_path(dest, &path) {
                return None;
            }
            return Some(TypeRef::Reference {
                segments: segments.to_vec(),
                generic_args: eval_args(self)?,
            });
        }
        let name = &segments[0];
        if let Some(bound) = env.get(name) {
            let (ty, bound_scope, bound_env) = (bound.ty.clone(), bound.scope, bound.env.clone());
            return self.eval(&ty, bound_scope, &bound_env, dest, hint, place);
        }
        match self.gctx.scopes.resolve_binding(scope, name) {
            Some(Binding::TypeParam) => {
                let owner = self.param_owner(scope, name)?;
                if self.param_owner(dest, name) == Some(owner) {
                    return Some(TypeRef::ident(name));
                }
                let bound = self.param_bound(owner, name)?;
                self.eval(&bound, owner, &Env::default(), dest, hint, place)
            }
            Some(Binding::Erased(erasure)) => Some(erasure.type_ref()),
            Some(Binding::Declared(id)) => {
                if let TypeKind::TypeAlias(alias) = &self.gctx.get_type(id).kind {
                    if !alias.type_params.is_empty() && self.alias_needs_eval(id) {
                        let alias = alias.clone();
                        if let Some(kept) =
                            self.projection(&alias, segments, generic_args, scope, env, dest)
                        {
                            return Some(kept);
                        }
                        return self.instantiate(&alias, generic_args, scope, env, dest, place);
                    }
                }
                if scope != dest && self.gctx.scopes.resolve(dest, name) != Some(id) {
                    return None;
                }
                Some(TypeRef::Reference {
                    segments: segments.to_vec(),
                    generic_args: eval_args(self)?,
                })
            }
            None => match Utility::parse(name) {
                // An object utility names its result wherever it's written,
                // so `Partial<D>[]` holds the `PartialD` a `Partial<D>`
                // alone is, and so does `Partial<T>[]` in an alias at `D`.
                Some(utility) if utility.is_object() => {
                    let written = TypeRef::Reference {
                        segments: segments.to_vec(),
                        generic_args: generic_args.to_vec(),
                    };
                    let hint = match env.0 {
                        None => self.spell_at(&written, scope, env, dest),
                        // What a parameter is bound to is written for `dest`.
                        Some(_) => {
                            let written = self.bound(&written, env);
                            self.spell_at(&written, dest, &Env::default(), dest)
                        }
                    };
                    self.eval_utility(utility, generic_args, scope, env, dest, &hint, place)
                }
                Some(utility) => {
                    self.eval_utility(utility, generic_args, scope, env, dest, hint, place)
                }
                None => Some(TypeRef::Reference {
                    segments: segments.to_vec(),
                    generic_args: eval_args(self)?,
                }),
            },
        }
    }

    /// `ty` with what each name `env` binds is bound to in its place, as
    /// the instantiation it is part of spells it.
    fn bound(&self, ty: &TypeRef, env: &Env) -> TypeRef {
        let mut names = Vec::new();
        idents(ty, &mut names);
        let bound: HashMap<String, TypeRef> = names
            .into_iter()
            .filter_map(|name| {
                let to = env.get(&name)?;
                let ty = self.bound(&to.ty, &to.env);
                Some((name, ty))
            })
            .collect();
        ty.substitute(&bound)
    }

    /// `alias<args>` kept as written, when one argument is a literal-only
    /// type parameter of the class or interface at `dest` and the alias
    /// maps each of its literals to literals: a [`Projection`] of it.
    ///
    /// [`Projection`]: crate::context::Projection
    fn projection(
        &mut self,
        alias: &TypeAliasDecl,
        segments: &[String],
        generic_args: &[TypeRef],
        scope: ScopeId,
        env: &Env,
        dest: ScopeId,
    ) -> Option<TypeRef> {
        let holders = &self.holders;
        let [arg] = generic_args else { return None };
        let mut name = arg.as_ident()?.to_string();
        let mut scope = scope;
        // A parameter bound to another, as `Pick` reads a parent's member.
        if let Some(bound) = env.get(&name) {
            name = bound.ty.as_ident()?.to_string();
            scope = bound.scope;
        }
        let name = name.as_str();
        if self.gctx.scopes.resolve_binding(scope, name) != Some(Binding::TypeParam) {
            return None;
        }
        let owner = self.param_owner(scope, name)?;
        let holder = *holders.get(&owner)?;
        if self.param_owner(dest, name) != Some(owner) || alias.type_params.len() != 1 {
            return None;
        }
        let bound = self.param_bound(owner, name)?;
        let bound = self.string_literals(&bound, owner)?;
        let p = &alias.type_params[0].name;
        let mut literals = Vec::new();
        for lit in bound {
            let env = Env::default().bind(
                p.clone(),
                TypeRef::StringLiteral(lit.clone()),
                dest,
                Env::default(),
            );
            let place = Placement {
                anchor: holder,
                scope: owner,
            };
            let result = self.eval(
                &alias.target,
                alias.body_scope,
                &env,
                dest,
                &alias.name,
                place,
            )?;
            literals.push((lit, self.string_literals(&result, dest)?));
        }
        let kept = TypeRef::Reference {
            segments: segments.to_vec(),
            generic_args: vec![TypeRef::ident(name)],
        };
        self.projections.insert(
            (owner, kept.format_ts()),
            crate::context::Projection {
                owner: holder,
                param: name.to_string(),
                alias: alias.name.clone(),
                literals,
            },
        );
        Some(kept)
    }

    /// Instantiate a generic alias whose target needs evaluation. An
    /// argument that is a type parameter out of scope at the destination is
    /// read at its bound.
    fn instantiate(
        &mut self,
        alias: &TypeAliasDecl,
        generic_args: &[TypeRef],
        scope: ScopeId,
        env: &Env,
        dest: ScopeId,
        place: Placement,
    ) -> Option<TypeRef> {
        let mut bound_env = Env::default();
        let mut spelled = Vec::new();
        for (i, p) in alias.type_params.iter().enumerate() {
            let mut arg = match (generic_args.get(i), &p.default) {
                (Some(arg), _) => self.eval(arg, scope, env, dest, &alias.name, place)?,
                (None, Some(default)) => self.eval(
                    default,
                    alias.body_scope,
                    &bound_env,
                    dest,
                    &alias.name,
                    place,
                )?,
                (None, None) => return None,
            };
            if let Some(name) = arg.as_ident() {
                if self.gctx.scopes.resolve_binding(dest, name) == Some(Binding::TypeParam) {
                    let owner = self.param_owner(dest, name)?;
                    let bound = self.param_bound(owner, name)?;
                    arg = self.eval(&bound, owner, &Env::default(), dest, &alias.name, place)?;
                }
            }
            spelled.push(spell(&arg));
            bound_env = bound_env.bind(p.name.clone(), arg, dest, Env::default());
        }
        let hint = instance_spelling(&to_pascal_case(&alias.name), &spelled, Some(self.taken()));
        self.eval(
            &alias.target,
            alias.body_scope,
            &bound_env,
            dest,
            &hint,
            place,
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn eval_utility(
        &mut self,
        utility: Utility,
        args: &[TypeRef],
        scope: ScopeId,
        env: &Env,
        dest: ScopeId,
        hint: &str,
        place: Placement,
    ) -> Option<TypeRef> {
        let first = args.first()?;
        if utility.is_object() {
            let source = self.shape(first, scope, env, dest, place)?;
            let props = self.utility_props(utility, &source, args, scope, env, dest, place)?;
            if props == source {
                return self.eval(first, scope, env, dest, &spell(first), place);
            }
            let place = self.beside(args, scope, env, &props, dest, place);
            return self.synth_dict(props, hint, true, dest, place);
        }
        let subject = self.eval(first, scope, env, dest, hint, place)?;
        if utility == Utility::NonNullable {
            let values = match subject.split_empties() {
                Some((values, _)) => values,
                None => subject,
            };
            // The empties of an alias, or of what an `Exclude` keeps of
            // one, are removed as its union's are, and one that holds none
            // stays as written.
            let mut members = Vec::new();
            for m in self.alias_members(&values, dest, place, 0) {
                match self.kept(&m, dest, place, 0) {
                    Some(kept) => members.extend(union_members(&kept)),
                    None => members.push(m),
                }
            }
            let kept: Vec<_> = members
                .iter()
                .filter(|m| !matches!(m, TypeRef::Null | TypeRef::Undefined))
                .cloned()
                .collect();
            return Some(match kept.len() {
                0 if !members.is_empty() => TypeRef::Never,
                n if n < members.len() => TypeRef::union(kept),
                // `T & {}`: `unknown` narrows to the empty object type.
                _ if values == TypeRef::Unknown => TypeRef::Object,
                _ => values,
            });
        }
        let test = self.eval(args.get(1)?, scope, env, dest, hint, place)?;
        let written = TypeRef::Reference {
            segments: vec![match utility {
                Utility::Extract => "Extract",
                _ => "Exclude",
            }
            .to_string()],
            generic_args: vec![subject.clone(), test.clone()],
        };
        let (kept, tested) = self.filter(utility, &subject, &test, dest, place, 0);
        // Filtering an alias's values keeps the utility, which the lowering
        // names, and nothing filtered keeps the subject. The lowering tests
        // each value for being one of the test's, so a test by `object` is
        // settled here.
        let by_object = union_members(&test).contains(&TypeRef::Object);
        if union_members(&subject).len() < tested {
            if kept.len() == tested {
                return Some(subject);
            }
            let literals = kept.iter().all(|k| matches!(k, TypeRef::StringLiteral(_)));
            if kept.len() > 1 && !literals && !by_object {
                return Some(written);
            }
        }
        Some(if kept.is_empty() {
            TypeRef::Never
        } else {
            TypeRef::union(kept)
        })
    }

    #[allow(clippy::too_many_arguments)]
    fn utility_props(
        &mut self,
        utility: Utility,
        source: &[Prop],
        args: &[TypeRef],
        scope: ScopeId,
        env: &Env,
        dest: ScopeId,
        place: Placement,
    ) -> Option<Vec<Prop>> {
        let mut props = source.to_vec();
        match utility {
            Utility::Partial => props.iter_mut().for_each(|p| p.optional = true),
            Utility::Required => props.iter_mut().for_each(|p| {
                if p.optional {
                    p.type_ref = without_undefined(&p.type_ref);
                }
                p.optional = false;
            }),
            Utility::Readonly => props.iter_mut().for_each(|p| p.readonly = true),
            Utility::Pick | Utility::Omit => {
                let keys = self.literal_set(args.get(1)?, scope, env, dest, place)?;
                props.retain(|p| keys.contains(&p.js_name) == (utility == Utility::Pick));
            }
            Utility::Exclude | Utility::Extract | Utility::NonNullable => unreachable!(),
        }
        Some(props)
    }

    /// The declaration a mapped type over `keyof T` maps, when its result has
    /// exactly that declaration's members: `PartialTemporalLike<TimeLikeObject>`
    /// makes optional what already is, so it is `TimeLikeObject` rather
    /// than a copy of it. Only a declaration the use site names the same
    /// way qualifies.
    fn same_shaped_source(
        &mut self,
        mapped: &MappedType,
        props: &[Prop],
        scope: ScopeId,
        env: &Env,
        dest: ScopeId,
        place: Placement,
    ) -> Option<TypeRef> {
        let source = homomorphic_source(&mapped.keys)?;
        let evaluated = self.declared_interface(source, scope, env, dest)?;
        let shape = self.shape(&evaluated, dest, &Env::default(), dest, place)?;
        // An optional property admits `undefined` whether or not its type
        // spells it out.
        let key = |props: &[Prop]| -> DictKey {
            props
                .iter()
                .map(|p| {
                    let ty = if p.optional {
                        without_undefined(&p.type_ref)
                    } else {
                        p.type_ref.clone()
                    };
                    (p.js_name.clone(), ty.format_ts(), p.optional, p.readonly)
                })
                .collect()
        };
        (key(&shape) == key(props)).then_some(evaluated)
    }

    /// `ty` as a reference to a declared, non-generic interface that `dest`
    /// names the same way, following the (already evaluated) `env`
    /// bindings. Anything else, a utility or another computed type
    /// included, is `None`: evaluating it here would synthesise a
    /// dictionary for a type this path then discards.
    fn declared_interface(
        &self,
        ty: &TypeRef,
        scope: ScopeId,
        env: &Env,
        dest: ScopeId,
    ) -> Option<TypeRef> {
        let TypeRef::Reference {
            segments,
            generic_args,
        } = ty
        else {
            return None;
        };
        if let [name] = segments.as_slice() {
            if let Some(bound) = env.get(name) {
                return self.declared_interface(&bound.ty, bound.scope, &bound.env, dest);
            }
        }
        if !generic_args.is_empty() {
            return None;
        }
        let path = segments.join(".");
        let id = self.gctx.resolve_path(scope, &path)?;
        if self.gctx.resolve_path(dest, &path) != Some(id)
            || !matches!(self.gctx.get_type(id).kind, TypeKind::Interface(_))
        {
            return None;
        }
        Some(ty.clone())
    }

    /// The members of an evaluated mapped type.
    fn mapped_props(
        &mut self,
        mapped: &MappedType,
        scope: ScopeId,
        env: &Env,
        dest: ScopeId,
        place: Placement,
    ) -> Option<Vec<Prop>> {
        let keys = self.literal_set(&mapped.keys, scope, env, dest, place)?;
        // Over `keyof T`, possibly filtered, the type is homomorphic: each
        // property keeps the modifiers (and, without a value, the type) it
        // has in `T`.
        let source = match homomorphic_source(&mapped.keys) {
            Some(t) => self.shape(t, scope, env, dest, place),
            None => None,
        };
        let mut props = Vec::new();
        for key in keys {
            let from = source
                .as_ref()
                .and_then(|props| props.iter().find(|p| p.js_name == key));
            let mut type_ref = match &mapped.value {
                Some(value) => {
                    let env = env.bind(
                        mapped.key.clone(),
                        TypeRef::StringLiteral(key.clone()),
                        dest,
                        Env::default(),
                    );
                    self.eval(value, scope, &env, dest, &key, place)?
                }
                None => {
                    let from = from?;
                    if from.method {
                        return None;
                    }
                    from.type_ref.clone()
                }
            };
            let modifier = |m: Option<Modifier>, inherited: bool| match m {
                Some(Modifier::Add) => true,
                Some(Modifier::Remove) => false,
                None => inherited,
            };
            if mapped.optional == Some(Modifier::Remove) && from.is_some_and(|p| p.optional) {
                type_ref = without_undefined(&type_ref);
            }
            props.push(Prop {
                js_name: key,
                type_ref,
                optional: modifier(mapped.optional, from.is_some_and(|p| p.optional)),
                readonly: modifier(mapped.readonly, from.is_some_and(|p| p.readonly)),
                doc: from.and_then(|p| p.doc.clone()),
                method: false,
            });
        }
        Some(props)
    }

    /// The properties of an object type, typed in `dest`, inherited ones
    /// included; `None` for anything that isn't one or can't be read.
    fn shape(
        &mut self,
        ty: &TypeRef,
        scope: ScopeId,
        env: &Env,
        dest: ScopeId,
        place: Placement,
    ) -> Option<Vec<Prop>> {
        if self.depth > MAX_DEPTH {
            return None;
        }
        self.depth += 1;
        let result = self.shape_inner(ty, scope, env, dest, place);
        self.depth -= 1;
        result
    }

    fn shape_inner(
        &mut self,
        ty: &TypeRef,
        scope: ScopeId,
        env: &Env,
        dest: ScopeId,
        place: Placement,
    ) -> Option<Vec<Prop>> {
        match ty {
            TypeRef::ObjectLiteral(props) => props
                .iter()
                .map(|p| {
                    let owner = self.owner.clone().unwrap_or_default();
                    let hint = owned(&owner, &p.name);
                    let said = format!("`{owner}.{}`", p.name);
                    let type_ref = self.saying(said, |e| {
                        e.eval(&p.type_ref, scope, env, dest, &hint, place)
                    })?;
                    Some(Prop {
                        js_name: p.name.clone(),
                        type_ref,
                        optional: p.optional,
                        readonly: p.readonly,
                        doc: p.doc.clone(),
                        method: false,
                    })
                })
                .collect(),
            TypeRef::Mapped(m) => self.mapped_props(m, scope, env, dest, place),
            TypeRef::Intersection(parts) => {
                let mut props: Vec<Prop> = Vec::new();
                for part in parts {
                    for p in self.shape(part, scope, env, dest, place)? {
                        if !props.iter().any(|q| q.js_name == p.js_name) {
                            props.push(p);
                        }
                    }
                }
                Some(props)
            }
            TypeRef::Reference {
                segments,
                generic_args,
            } => {
                if segments.len() == 1 {
                    if let Some(bound) = env.get(&segments[0]) {
                        let (ty, bound_scope, bound_env) =
                            (bound.ty.clone(), bound.scope, bound.env.clone());
                        return self.shape(&ty, bound_scope, &bound_env, dest, place);
                    }
                    match self.gctx.scopes.resolve_binding(scope, &segments[0]) {
                        Some(Binding::TypeParam) => {
                            let owner = self.param_owner(scope, &segments[0])?;
                            let bound = self.param_bound(owner, &segments[0])?;
                            return self.shape(&bound, owner, &Env::default(), dest, place);
                        }
                        Some(Binding::Erased(_)) => return None,
                        None => {
                            let utility = Utility::parse(&segments[0])?;
                            // `Exclude<Options, "id">` filters a union, so an
                            // object passes through whole.
                            if !utility.is_object() {
                                let t = self.eval(ty, scope, env, dest, "", place)?;
                                if matches!(t, TypeRef::Never) || &t == ty {
                                    return None;
                                }
                                return self.shape(&t, dest, &Env::default(), dest, place);
                            }
                            let source =
                                self.shape(generic_args.first()?, scope, env, dest, place)?;
                            return self.utility_props(
                                utility,
                                &source,
                                generic_args,
                                scope,
                                env,
                                dest,
                                place,
                            );
                        }
                        Some(Binding::Declared(_)) => {}
                    }
                }
                let Some(id) = self.gctx.resolve_path(scope, &segments.join(".")) else {
                    return self.synth_props(scope, segments);
                };
                self.shape_of_decl(id, generic_args, scope, env, dest, place)
            }
            _ => None,
        }
    }

    fn shape_of_decl(
        &mut self,
        id: TypeId,
        generic_args: &[TypeRef],
        scope: ScopeId,
        env: &Env,
        dest: ScopeId,
        place: Placement,
    ) -> Option<Vec<Prop>> {
        let name = match &*self.evaluated(id) {
            TypeKind::Interface(i) => i.name.clone(),
            TypeKind::Class(c) => c.name.clone(),
            TypeKind::TypeAlias(a) => a.name.clone(),
            _ => return None,
        };
        // What its members declare is its own, as its own rewrite has it,
        // so reading it from another declaration declares nothing twice.
        let beside = self.gctx.get_type(id).scope_id;
        let place =
            match self.rewrites.contains(&id) && self.gctx.scopes.chain(dest).contains(&beside) {
                true => Placement {
                    anchor: id,
                    scope: beside,
                },
                false => place,
            };
        let outer = self.owner.replace(name);
        let props = self.decl_props(id, generic_args, scope, env, dest, place);
        self.owner = outer;
        props
    }

    fn decl_props(
        &mut self,
        id: TypeId,
        generic_args: &[TypeRef],
        scope: ScopeId,
        env: &Env,
        dest: ScopeId,
        place: Placement,
    ) -> Option<Vec<Prop>> {
        let kind = self.evaluated(id);
        let (type_params, body_scope) = match &*kind {
            TypeKind::Interface(i) => (&i.type_params, i.body_scope),
            TypeKind::Class(c) => (&c.type_params, c.body_scope),
            TypeKind::TypeAlias(a) => (&a.type_params, a.body_scope),
            _ => return None,
        };
        let mut bound_env = Env::default();
        for (i, p) in type_params.iter().enumerate() {
            match (generic_args.get(i), &p.default) {
                (Some(arg), _) => {
                    bound_env = bound_env.bind(p.name.clone(), arg.clone(), scope, env.clone());
                }
                (None, Some(default)) => {
                    bound_env = bound_env.bind(
                        p.name.clone(),
                        default.clone(),
                        body_scope,
                        bound_env.clone(),
                    );
                }
                (None, None) => {}
            }
        }
        let (members, extends): (&[Member], Vec<crate::ir::Heritage>) = match &*kind {
            TypeKind::Interface(i) => (&i.members, i.extends.clone()),
            TypeKind::Class(c) => (&c.members, c.extends.clone()),
            TypeKind::TypeAlias(a) => {
                let target = a.target.clone();
                return self.shape(&target, body_scope, &bound_env, dest, place);
            }
            _ => return None,
        };
        let mut props: Vec<Prop> = Vec::new();
        for m in members {
            let (js_name, type_ref, optional, member_scope, doc) = match m {
                Member::Getter(g) => (&g.js_name, &g.type_ref, g.optional, g.scope, &g.doc),
                Member::Method(m) => {
                    if !props.iter().any(|p| p.js_name == m.js_name) {
                        props.push(Prop {
                            js_name: m.js_name.clone(),
                            type_ref: TypeRef::Unresolved("method".into()),
                            optional: m.optional,
                            readonly: true,
                            doc: m.doc.clone(),
                            method: true,
                        });
                    }
                    continue;
                }
                _ => continue,
            };
            if props.iter().any(|p| &p.js_name == js_name) {
                continue;
            }
            let readonly = !members
                .iter()
                .any(|m| matches!(m, Member::Setter(s) if &s.js_name == js_name));
            let hint = owned(self.owner.as_deref().unwrap_or_default(), js_name);
            props.push(Prop {
                js_name: js_name.clone(),
                type_ref: self.eval_named(
                    type_ref,
                    member_scope,
                    &bound_env,
                    dest,
                    &hint,
                    place,
                )?,
                optional,
                readonly,
                doc: doc.clone(),
                method: false,
            });
        }
        for heritage in extends {
            for p in self.shape(&heritage.type_ref, heritage.scope, &bound_env, dest, place)? {
                if !props.iter().any(|q| q.js_name == p.js_name) {
                    props.push(p);
                }
            }
        }
        Some(props)
    }

    /// The union of `members`. One mixing string literals with string enums
    /// reads the enums as their literals, so the whole is one literal set.
    fn literal_union(&mut self, members: Vec<TypeRef>, dest: ScopeId) -> TypeRef {
        let members: Vec<TypeRef> = members
            .into_iter()
            .flat_map(|m| union_members(&m))
            .collect();
        let has_literal = members
            .iter()
            .any(|m| matches!(m, TypeRef::StringLiteral(_)));
        let mut expanded = Vec::new();
        let mut has_enum = false;
        for m in &members {
            match self.string_literals(m, dest) {
                Some(literals) if matches!(m, TypeRef::Reference { .. }) => {
                    has_enum = true;
                    expanded.extend(literals.into_iter().map(TypeRef::StringLiteral));
                }
                _ => expanded.push(m.clone()),
            }
        }
        if has_literal && has_enum {
            TypeRef::union(expanded)
        } else {
            TypeRef::union(members)
        }
    }

    /// The string literals `ty` evaluates to, in order.
    fn literal_set(
        &mut self,
        ty: &TypeRef,
        scope: ScopeId,
        env: &Env,
        dest: ScopeId,
        place: Placement,
    ) -> Option<Vec<String>> {
        let evaluated = self.eval(ty, scope, env, dest, "", place)?;
        self.string_literals(&evaluated, dest)
    }

    /// Whether `t` names a primitive through non-generic aliases.
    fn primitive_alias(&mut self, t: &TypeRef, scope: ScopeId, depth: u32) -> bool {
        let TypeRef::Reference {
            segments,
            generic_args,
        } = t
        else {
            return false;
        };
        if !generic_args.is_empty() || depth >= 32 {
            return false;
        }
        let Some(id) = self.gctx.resolve_path(scope, &segments.join(".")) else {
            return false;
        };
        let TypeKind::TypeAlias(a) = &*self.evaluated(id) else {
            return false;
        };
        if !a.type_params.is_empty() {
            return false;
        }
        let (target, at) = (a.target.clone(), a.body_scope);
        match &target {
            TypeRef::Intersection(parts) => parts
                .iter()
                .any(|p| primitive(p) || self.primitive_alias(p, at, depth + 1)),
            t => primitive(t) || self.primitive_alias(t, at, depth + 1),
        }
    }

    /// The members of `subject` an `Exclude` or `Extract` by `test` keeps,
    /// and how many it tested.
    fn filter(
        &mut self,
        utility: Utility,
        subject: &TypeRef,
        test: &TypeRef,
        dest: ScopeId,
        place: Placement,
        depth: u32,
    ) -> (Vec<TypeRef>, usize) {
        // A string enum tests as its literals.
        let mut expanded_test = Vec::new();
        for t in union_members(test) {
            match self.string_literals(&t, dest) {
                Some(literals) if matches!(t, TypeRef::Reference { .. }) => {
                    expanded_test.extend(literals.into_iter().map(TypeRef::StringLiteral));
                }
                _ => expanded_test.push(t),
            }
        }
        let test = expanded_test;
        let has_literals = test.iter().any(|t| matches!(t, TypeRef::StringLiteral(_)));
        let members = self.alias_members(subject, dest, place, depth);
        let mut kept = Vec::new();
        let mut tested = 0;
        for member in members {
            // Testing an enum's variants against literals reads the enum
            // as its literals.
            let expanded = match (&member, has_literals) {
                (TypeRef::Reference { .. }, true) => self
                    .string_literals(&member, dest)
                    .map(|lits| lits.into_iter().map(TypeRef::StringLiteral).collect()),
                _ => None,
            };
            for m in expanded.unwrap_or_else(|| vec![member.clone()]) {
                tested += 1;
                let object = test.contains(&TypeRef::Object) && self.object(&m, dest, 0);
                let matched = object || test.iter().any(|t| assignable(&m, t));
                if matched == (utility == Utility::Extract) {
                    kept.push(m);
                }
            }
        }
        (kept, tested)
    }

    /// Whether `ty` is plainly assignable to `object`: a list, a tuple, a
    /// function, a class or an interface, or an alias of one. A type
    /// parameter may be one or not, and is left as any type no test
    /// equals, as is what an alias with parameters makes of its arguments.
    fn object(&mut self, ty: &TypeRef, scope: ScopeId, depth: u32) -> bool {
        match ty {
            TypeRef::Array(_) | TypeRef::Tuple(_) | TypeRef::Function(_) => true,
            TypeRef::Reference { segments, .. } => {
                let Some(id) = self.gctx.resolve_path(scope, &segments.join(".")) else {
                    return self.synth_props(scope, segments).is_some();
                };
                let alias = match &*self.evaluated(id) {
                    TypeKind::Class(_) | TypeKind::Interface(_) => return true,
                    TypeKind::TypeAlias(a) if a.type_params.is_empty() && depth < 32 => {
                        (a.target.clone(), a.body_scope)
                    }
                    _ => return false,
                };
                self.object(&alias.0, alias.1, depth + 1)
            }
            _ => false,
        }
    }

    /// The union an `Exclude` or `Extract` that stays as written keeps of
    /// an alias.
    fn kept(
        &mut self,
        ty: &TypeRef,
        scope: ScopeId,
        place: Placement,
        depth: u32,
    ) -> Option<TypeRef> {
        let TypeRef::Reference {
            segments,
            generic_args,
        } = ty
        else {
            return None;
        };
        let utility = match (segments.as_slice(), generic_args.len()) {
            ([n], 2) if n == "Exclude" => Utility::Exclude,
            ([n], 2) if n == "Extract" => Utility::Extract,
            _ => return None,
        };
        if depth >= 32 {
            return None;
        }
        let (subject, test) = (&generic_args[0], &generic_args[1]);
        let (kept, _) = self.filter(utility, subject, test, scope, place, depth + 1);
        Some(TypeRef::union(kept))
    }

    /// The members of the union `ty`, through aliases of unions that aren't
    /// string literals alone (`Exclude<Filter, string[]>` filters `Filter`'s
    /// members, and `NonNullable<Maybe<T>>` those of `Maybe` over `T`),
    /// aliases of those, and what a utility keeps of one.
    fn alias_members(
        &mut self,
        ty: &TypeRef,
        scope: ScopeId,
        place: Placement,
        depth: u32,
    ) -> Vec<TypeRef> {
        let mut out = Vec::new();
        for member in union_members(ty) {
            let target = match &member {
                TypeRef::Reference {
                    segments,
                    generic_args,
                } if depth < 32 => self
                    .gctx
                    .resolve_path(scope, &segments.join("."))
                    .and_then(|id| match &*self.evaluated(id) {
                        TypeKind::TypeAlias(a)
                            if a.type_params.len() >= generic_args.len()
                                && matches!(
                                    &a.target,
                                    TypeRef::Union(_) | TypeRef::Reference { .. }
                                ) =>
                        {
                            let mut env = Env::default();
                            for (i, p) in a.type_params.iter().enumerate() {
                                // A default reads the parameters before it.
                                let (arg, at, of) = match generic_args.get(i) {
                                    Some(arg) => (arg, scope, Env::default()),
                                    None => (p.default.as_ref()?, a.body_scope, env.clone()),
                                };
                                env = env.bind(p.name.clone(), arg.clone(), at, of);
                            }
                            Some((a.target.clone(), a.body_scope, env))
                        }
                        _ => None,
                    })
                    .filter(|_| self.string_literals(&member, scope).is_none()),
                _ => None,
            };
            let inner = target
                .and_then(|(t, at, env)| {
                    let t = self.eval(&t, at, &env, scope, "", place)?;
                    Some(self.kept(&t, scope, place, depth).unwrap_or(t))
                })
                .map(|t| self.alias_members(&t, scope, place, depth + 1));
            match inner {
                // An alias of an alias reads as the union it reaches, and
                // one that reaches none stays the alias.
                Some(inner) if inner.len() > 1 => out.extend(inner),
                _ => out.push(member),
            }
        }
        out
    }

    /// The string literals of an evaluated type, reading a string enum
    /// (or an alias of one) as its variants. `None` for anything else.
    fn string_literals(&mut self, ty: &TypeRef, scope: ScopeId) -> Option<Vec<String>> {
        self.string_literals_in(ty, scope, 0)
    }

    fn string_literals_in(
        &mut self,
        ty: &TypeRef,
        scope: ScopeId,
        depth: u32,
    ) -> Option<Vec<String>> {
        if depth > 32 {
            return None;
        }
        let mut out = Vec::new();
        for member in union_members(ty) {
            match member {
                TypeRef::StringLiteral(s) => out.push(s),
                TypeRef::Never => {}
                TypeRef::Reference { segments, .. } => {
                    let Some(id) = self.gctx.resolve_path(scope, &segments.join(".")) else {
                        out.extend(self.synth_literals(scope, &segments)?);
                        continue;
                    };
                    match &*self.evaluated(id) {
                        TypeKind::StringEnum(e) => {
                            out.extend(e.variants.iter().map(|v| v.js_value.clone()));
                        }
                        TypeKind::TypeAlias(a) if a.type_params.is_empty() => {
                            let (target, body_scope) = (a.target.clone(), a.body_scope);
                            out.extend(self.string_literals_in(&target, body_scope, depth + 1)?);
                        }
                        _ => return None,
                    }
                }
                _ => return None,
            }
        }
        let mut seen = HashSet::new();
        out.retain(|s| seen.insert(s.clone()));
        Some(out)
    }

    /// A synthesised declaration named by `segments`, visible from `scope`.
    /// Synths are declared once the pass ends, so until then a reference to
    /// one resolves here.
    fn synth(&self, scope: ScopeId, segments: &[String]) -> Option<&Synth> {
        if segments.len() != 1 {
            return None;
        }
        let chain = self.gctx.scopes.chain(scope);
        self.synths
            .iter()
            .find(|s| s.name == segments[0] && chain.contains(&s.place.scope))
    }

    /// Notes what a type written into a declaration refers to.
    fn name(&mut self, ty: &TypeRef) {
        references(ty, &mut |segments, _| {
            if let [name] = segments {
                self.named.insert(name.clone());
            }
        });
    }

    /// The synthesised declarations that are named. Reading a type's
    /// members evaluates each, and the one read may be the only one
    /// written: `Box<string>["q"]` declares nothing for `p`.
    fn named_synths(&mut self) -> Vec<Synth> {
        let mut synths = std::mem::take(&mut self.synths);
        let mut kept = vec![false; synths.len()];
        let mut found = true;
        while std::mem::take(&mut found) {
            for (synth, kept) in synths.iter().zip(&mut kept) {
                if *kept || !self.named.contains(&synth.name) {
                    continue;
                }
                (*kept, found) = (true, true);
                // A dictionary that stays names the types of its members.
                if let SynthKind::Dict { props, .. } = &synth.kind {
                    props.iter().for_each(|p| self.name(&p.type_ref));
                }
            }
        }
        let mut kept = kept.into_iter();
        synths.retain(|_| kept.next().unwrap());
        synths
    }

    fn synth_literals(&self, scope: ScopeId, segments: &[String]) -> Option<Vec<String>> {
        match &self.synth(scope, segments)?.kind {
            SynthKind::Enum(literals) => Some(literals.clone()),
            SynthKind::Dict { .. } => None,
        }
    }

    fn synth_props(&self, scope: ScopeId, segments: &[String]) -> Option<Vec<Prop>> {
        match &self.synth(scope, segments)?.kind {
            SynthKind::Dict { props, .. } => Some(props.clone()),
            SynthKind::Enum(_) => None,
        }
    }

    /// The type parameters in scope at `dest` that `props` mention.
    fn captured_params(&self, props: &[Prop], dest: ScopeId) -> Vec<String> {
        let mut names = Vec::new();
        for p in props {
            idents(&p.type_ref, &mut names);
        }
        let mut seen = HashSet::new();
        names.retain(|n| {
            self.gctx.scopes.resolve_binding(dest, n) == Some(Binding::TypeParam)
                && seen.insert(n.clone())
        });
        names
    }

    /// The spelling of `ty` at a use site. A type parameter that stays
    /// generic in the result, one in scope at `dest` passed on to an inner
    /// type, is left out: `Partial<Box<T>>` is `PartialBox`, generic over
    /// `T`, while `Partial<T>` evaluates at `T`'s bound and is `PartialT`.
    fn spell_at(&self, ty: &TypeRef, scope: ScopeId, env: &Env, dest: ScopeId) -> String {
        let mut names = Vec::new();
        idents(ty, &mut names);
        let kept: HashSet<String> = names
            .into_iter()
            .filter(|n| {
                env.get(n).is_none()
                    && self
                        .param_owner(scope, n)
                        .is_some_and(|owner| self.param_owner(dest, n) == Some(owner))
            })
            .collect();
        spell_in(ty, &kept, 0, Some(self.taken()))
    }

    fn taken(&self) -> Taken<'_> {
        Taken {
            used: &self.used,
            short: &self.short,
        }
    }

    /// The body scope declaring the type parameter `name` visible from
    /// `scope`, if a declared type doesn't shadow it first.
    fn param_owner(&self, scope: ScopeId, name: &str) -> Option<ScopeId> {
        for s in self.gctx.scopes.chain(scope) {
            match self.gctx.scopes.get(s).get_binding(name) {
                Some(Binding::TypeParam) => return Some(s),
                Some(Binding::Declared(_) | Binding::Erased(_)) => return None,
                None => {}
            }
        }
        None
    }

    fn param_bound(&self, owner: ScopeId, name: &str) -> Option<TypeRef> {
        self.params_of
            .get(&owner)?
            .iter()
            .find(|p| p.name == name)?
            .constraint
            .clone()
    }

    /// Name an evaluated type that has no name of its own: string literals
    /// become a string enum under `hint`. A result that is a reference,
    /// or has no literal of its own, stays as it is.
    fn materialize(
        &mut self,
        result: TypeRef,
        hint: &str,
        dest: ScopeId,
        place: Placement,
    ) -> TypeRef {
        let (values, empties) = match result.split_empties() {
            Some((values, n)) => (values, Some(n)),
            None => (result, None),
        };
        let has_literal = union_members(&values)
            .iter()
            .any(|m| matches!(m, TypeRef::StringLiteral(_)));
        let values = match self.string_literals(&values, dest) {
            Some(literals) if has_literal && !literals.is_empty() => {
                self.synth_enum(literals, hint, dest, place)
            }
            _ => values,
        };
        match empties {
            Some(n) => values.with_empties(n),
            None => values,
        }
    }

    fn synth_enum(
        &mut self,
        literals: Vec<String>,
        hint: &str,
        dest: ScopeId,
        place: Placement,
    ) -> TypeRef {
        if !self.gctx.scopes.chain(dest).contains(&place.scope) {
            return TypeRef::union(literals.into_iter().map(TypeRef::StringLiteral));
        }
        let key = (place.scope, literals);
        if let Some(name) = self.enum_names.get(&key) {
            return TypeRef::ident(name.clone());
        }
        let name = self.used.declare(hint);
        self.enum_names.insert(key.clone(), name.clone());
        self.synths.push(Synth {
            name: name.clone(),
            place,
            kind: SynthKind::Enum(key.1),
            said: self.said.clone(),
        });
        TypeRef::ident(name)
    }

    /// Where a utility's dictionary is declared: beside the innermost
    /// declaration its arguments or members name, which every use that
    /// spells it the same shares, and at `place` where that's no further out,
    /// isn't the input's to declare beside, or doesn't see each of them.
    fn beside(
        &self,
        args: &[TypeRef],
        scope: ScopeId,
        env: &Env,
        props: &[Prop],
        dest: ScopeId,
        place: Placement,
    ) -> Placement {
        let mut named = Vec::new();
        for arg in args {
            self.named_by(arg, scope, env, &mut named);
        }
        for p in props {
            self.named_by(&p.type_ref, dest, &Env::default(), &mut named);
        }
        let chain = self.gctx.scopes.chain(dest);
        let depth = |scope: ScopeId| chain.iter().position(|s| *s == scope);
        let innermost = named
            .iter()
            .filter_map(|(_, (head, _))| *head)
            .filter_map(|(scope, anchor)| Some((depth(scope)?, scope, anchor)))
            .min_by_key(|(depth, ..)| *depth);
        match (innermost, depth(place.scope)) {
            (Some((depth, scope, Some(anchor))), Some(own))
                if depth > own
                    && self.rewrites.contains(&anchor)
                    && named
                        .iter()
                        .all(|(path, read)| self.referent(scope, path) == *read) =>
            {
                Placement { anchor, scope }
            }
            _ => place,
        }
    }

    /// Each path `ty`, written in `scope` under `env`, refers by, with its
    /// [`referent`](Self::referent).
    fn named_by(
        &self,
        ty: &TypeRef,
        scope: ScopeId,
        env: &Env,
        out: &mut Vec<(Vec<String>, Referent)>,
    ) {
        let mut paths = Vec::new();
        references(ty, &mut |segments, _| paths.push(segments.to_vec()));
        for segments in paths {
            if let Some(bound) = env.get(&segments[0]).filter(|_| segments.len() == 1) {
                self.named_by(&bound.ty, bound.scope, &bound.env, out);
            } else {
                let read = self.referent(scope, &segments);
                out.push((segments, read));
            }
        }
    }

    /// What `path` is at `scope`: the [`binder`](Self::binder) of its first
    /// name, and what a qualified one resolves to, which a namespace an
    /// import names decides and no binder does.
    fn referent(&self, scope: ScopeId, path: &[String]) -> Referent {
        let whole = match path.len() {
            1 => None,
            _ => self.gctx.resolve_path(scope, &path.join(".")),
        };
        (self.binder(scope, &path[0]), whole)
    }

    /// The scope that binds `name` as `scope` reads it, and the declaration
    /// it is there: none for an import not yet resolved.
    fn binder(&self, scope: ScopeId, name: &str) -> Option<(ScopeId, Option<TypeId>)> {
        if let Some(synth) = self.synth(scope, std::slice::from_ref(&name.to_string())) {
            return Some((synth.place.scope, Some(synth.place.anchor)));
        }
        match self.gctx.scopes.resolve_binding(scope, name) {
            Some(Binding::Declared(id)) => Some((self.gctx.get_type(id).scope_id, Some(id))),
            Some(_) => None,
            None => {
                let chain = self.gctx.scopes.chain(scope);
                let imports = self.gctx.pending_imports.iter();
                let import = imports
                    .filter(|i| i.local_name == name)
                    .filter_map(|i| Some((chain.iter().position(|s| *s == i.scope)?, i.scope)))
                    .min()?;
                Some((import.1, None))
            }
        }
    }

    /// The dictionary of `props`, declared under `hint` unless one of the
    /// same members has a name this use takes: the same name's, or its
    /// anchor's where neither is an evaluation.
    fn synth_dict(
        &mut self,
        props: Vec<Prop>,
        hint: &str,
        evaluation: bool,
        dest: ScopeId,
        place: Placement,
    ) -> Option<TypeRef> {
        if props.iter().any(|p| p.method) {
            return None;
        }
        // The use site must see the declaration beside its anchor.
        if !self.gctx.scopes.chain(dest).contains(&place.scope) {
            return None;
        }
        let captured = self.captured_params(&props, dest);
        let reference = |name: String| TypeRef::Reference {
            segments: vec![name],
            generic_args: captured.iter().map(TypeRef::ident).collect(),
        };
        let key = (place.scope, dict_key(&props));
        let same = self.dict_names.get(&key).and_then(|named| {
            named.iter().find(|n| {
                let inline = !evaluation && !n.evaluation;
                n.asked == hint || (inline && n.anchor == place.anchor)
            })
        });
        if let Some(same) = same {
            return Some(reference(same.name.clone()));
        }
        let name = self.used.declare(hint);
        self.dict_names.entry(key).or_default().push(DictName {
            anchor: place.anchor,
            asked: hint.to_string(),
            name: name.clone(),
            evaluation,
        });
        let type_params = captured
            .iter()
            .map(|name| TypeParam {
                name: name.clone(),
                constraint: None,
                default: None,
            })
            .collect();
        self.synths.push(Synth {
            name: name.clone(),
            place,
            kind: SynthKind::Dict { props, type_params },
            said: self.said.clone(),
        });
        Some(reference(name))
    }
}

/// The `T` a mapped type over `keyof T`, possibly filtered through
/// `Exclude` / `Extract`, is homomorphic in.
fn homomorphic_source(keys: &TypeRef) -> Option<&TypeRef> {
    match keys {
        TypeRef::KeyOf(t) => Some(t),
        TypeRef::Reference {
            segments,
            generic_args,
        } if segments.len() == 1 && matches!(segments[0].as_str(), "Exclude" | "Extract") => {
            homomorphic_source(generic_args.first()?)
        }
        _ => None,
    }
}

/// The first property of one object arm of a union that no other object arm
/// has, which tells the arm apart: `{ color } | { top, left }` names its
/// arms `…Color` and `…Top`.
fn own_prop<'a>(props: &'a [crate::ir::ObjectProp], members: &[TypeRef]) -> Option<&'a str> {
    props
        .iter()
        .find(|p| {
            members.iter().all(|m| match m {
                TypeRef::ObjectLiteral(other) if !std::ptr::eq(other.as_slice(), props) => {
                    !other.iter().any(|o| o.name == p.name)
                }
                _ => true,
            })
        })
        .map(|p| p.name.as_str())
}

/// What a path refers to from a scope: see [`Eval::referent`].
type Referent = (Option<(ScopeId, Option<TypeId>)>, Option<TypeId>);

/// The identity of a dictionary's members, so one shape is one type.
type DictKey = Vec<(String, String, bool, bool)>;

fn dict_key(props: &[Prop]) -> DictKey {
    props
        .iter()
        .map(|p| {
            (
                p.js_name.clone(),
                p.type_ref.format_ts(),
                p.optional,
                p.readonly,
            )
        })
        .collect()
}

fn is_plain_alias(kind: &TypeKind) -> bool {
    matches!(kind, TypeKind::TypeAlias(a) if a.type_params.is_empty())
}

/// `-?` on an optional property removes `undefined` from its type as well.
fn without_undefined(ty: &TypeRef) -> TypeRef {
    TypeRef::union(
        union_members(ty)
            .into_iter()
            .filter(|m| !matches!(m, TypeRef::Undefined | TypeRef::Void)),
    )
}

/// Every single-segment name `ty` mentions, type parameters included.
fn idents(ty: &TypeRef, out: &mut Vec<String>) {
    references(ty, &mut |segments, generic_args| {
        if segments.len() == 1 && generic_args.is_empty() {
            out.push(segments[0].clone());
        }
    });
}

/// Calls `f` with the path and arguments of each reference in `ty`, one
/// in another's arguments after it.
pub(crate) fn references(ty: &TypeRef, f: &mut impl FnMut(&[String], &[TypeRef])) {
    each_type(ty, &mut |ty| {
        if let TypeRef::Reference {
            segments,
            generic_args,
        } = ty
        {
            f(segments, generic_args);
        }
    });
}

/// Calls `f` with `ty` and each type written in it, the outer first.
pub(crate) fn each_type(ty: &TypeRef, f: &mut impl FnMut(&TypeRef)) {
    f(ty);
    match ty {
        TypeRef::Reference { generic_args, .. } => {
            generic_args.iter().for_each(|a| each_type(a, f))
        }
        TypeRef::Array(e) | TypeRef::KeyOf(e) => each_type(e, f),
        TypeRef::Union(u) => u.members().iter().for_each(|m| each_type(m, f)),
        TypeRef::Intersection(v) | TypeRef::Tuple(v) => v.iter().for_each(|m| each_type(m, f)),
        TypeRef::Function(sig) => {
            sig.params.iter().for_each(|p| each_type(&p.type_ref, f));
            each_type(&sig.return_type, f);
        }
        TypeRef::IndexedAccess(o, i) => {
            each_type(o, f);
            each_type(i, f);
        }
        TypeRef::Mapped(m) => {
            each_type(&m.keys, f);
            m.value.iter().for_each(|v| each_type(v, f));
        }
        TypeRef::ObjectLiteral(props) => props.iter().for_each(|p| each_type(&p.type_ref, f)),
        _ => {}
    }
}

fn union_members(ty: &TypeRef) -> Vec<TypeRef> {
    match ty {
        TypeRef::Union(u) => u.members().to_vec(),
        other => vec![other.clone()],
    }
}

/// Whether `ty` is assignable to `to` for the purposes of `Exclude` and
/// `Extract`: equal, or a literal of `to`'s primitive. What is assignable
/// to `object` takes the declarations to tell: [`Eval::object`].
fn assignable(ty: &TypeRef, to: &TypeRef) -> bool {
    ty == to
        || matches!(
            (ty, to),
            (TypeRef::StringLiteral(_), TypeRef::String)
                | (TypeRef::NumberLiteral(..), TypeRef::Number)
                | (TypeRef::BooleanLiteral(_), TypeRef::Boolean)
        )
        || matches!(to, TypeRef::Any | TypeRef::Unknown)
}

/// Why `ty` reads as `approx`, unless it only drops a `Readonly`, which
/// is the type itself to the IR.
fn not_evaluated(ty: &TypeRef, approx: &TypeRef) -> Option<String> {
    if without_readonly(ty) == *approx {
        return None;
    }
    let (ty, approx) = (ty.format_ts(), approx.format_ts());
    Some(match ty == approx {
        true => format!("`{ty}` could not be evaluated"),
        false => format!("`{ty}` could not be evaluated, approximating as `{approx}`"),
    })
}

fn without_readonly(ty: &TypeRef) -> TypeRef {
    match ty {
        TypeRef::Reference {
            segments,
            generic_args,
        } => match (segments.as_slice(), generic_args.as_slice()) {
            ([n], [t]) if n == "Readonly" => without_readonly(t),
            _ => TypeRef::Reference {
                segments: segments.clone(),
                generic_args: generic_args.iter().map(without_readonly).collect(),
            },
        },
        other => other.clone(),
    }
}

/// The lowering a type had before evaluation existed, for one that can't
/// be evaluated: a utility is its first argument, the rest erase.
fn fallback(ty: &TypeRef) -> TypeRef {
    match ty {
        TypeRef::Reference {
            segments,
            generic_args,
        } => {
            if segments.len() == 1 && Utility::parse(&segments[0]).is_some() {
                return generic_args.first().map_or(TypeRef::Object, fallback);
            }
            TypeRef::Reference {
                segments: segments.clone(),
                generic_args: generic_args.iter().map(fallback).collect(),
            }
        }
        TypeRef::Array(e) => TypeRef::Array(Box::new(fallback(e))),
        TypeRef::Union(u) => TypeRef::union(u.members().iter().map(fallback)),
        TypeRef::Intersection(v) => simplify_intersection(v.iter().map(fallback).collect()),
        TypeRef::Tuple(v) => TypeRef::Tuple(v.iter().map(fallback).collect()),
        TypeRef::KeyOf(_) => TypeRef::Unresolved("keyof".into()),
        TypeRef::IndexedAccess(..) => TypeRef::Unresolved("indexed access type".into()),
        TypeRef::Mapped(_) => TypeRef::Unresolved("mapped type".into()),
        TypeRef::Template { .. } => TypeRef::String,
        TypeRef::ObjectLiteral(_) => TypeRef::Object,
        other => other.clone(),
    }
}

/// The names a spelling can't take, and the short instance names given so
/// far: an instantiation keeps its own at every use.
#[derive(Clone, Copy)]
pub(crate) struct Taken<'a> {
    used: &'a Used,
    short: &'a RefCell<HashMap<String, String>>,
}

/// The spelling of `name<args>`: its [`instance_name`] unless that is
/// `taken` by anything else, else the name followed by each argument.
pub(crate) fn instance_spelling(name: &str, args: &[String], taken: Option<Taken<'_>>) -> String {
    let full = format!("{name}{}", args.concat());
    let Some(short) = instance_name(name, args) else {
        return full;
    };
    let Some(taken) = taken else {
        return short;
    };
    let mut given = taken.short.borrow_mut();
    match given.get(&short) {
        Some(instance) if *instance == full => short,
        None if !taken.used.contains(&short) => {
            given.insert(short.clone(), full);
            short
        }
        _ => full,
    }
}

/// The short name of a one-argument generic alias instantiation, when the
/// argument fills the role the alias name ends with. An alias name is read
/// as its first word, the head (`Partial`, `Pluralize`), then
/// the role of its argument (`TemporalLike`, `Unit`). When the role's last
/// word is also a word of the argument's spelling, the argument says what
/// the role does, so the instantiation is the head followed by the
/// argument: `PartialTemporalLike<ZonedDateTimeLikeObject>` is
/// `PartialZonedDateTimeLikeObject` and `PluralizeUnit<"day" | TimeUnit>`
/// is `PluralizeDayOrTimeUnit`. `None` keeps `<Alias><Argument>`.
fn instance_name(alias: &str, spelled: &[String]) -> Option<String> {
    let [arg] = spelled else {
        return None;
    };
    let alias_words = ts_gen_abi::naming::words(alias);
    let [head, .., role_end] = alias_words.as_slice() else {
        return None;
    };
    ts_gen_abi::naming::words(arg)
        .contains(role_end)
        .then(|| format!("{}{arg}", to_pascal_case(head)))
}

/// A PascalCase spelling of a type for naming what it evaluates to:
/// `PluralizeUnit<"day" | TimeUnit>` is `PluralizeUnitDayOrTimeUnit`. A
/// literal, and a type with no spelling of its own, is the words of its
/// text, so the spelling holds only what an identifier does.
fn spell(ty: &TypeRef) -> String {
    spell_in(ty, &HashSet::new(), 0, None)
}

/// `spell`, leaving out a `generic` parameter where it is an argument of
/// an inner type (`depth` counts the references entered). A short
/// [`instance_name`] already in `taken` falls back to the full spelling.
fn spell_in(
    ty: &TypeRef,
    generic: &HashSet<String>,
    depth: u32,
    taken: Option<Taken<'_>>,
) -> String {
    let spell = |t: &TypeRef| spell_in(t, generic, depth, taken);
    match ty {
        TypeRef::Reference {
            segments,
            generic_args,
        } => {
            let args: Vec<String> = generic_args
                .iter()
                .filter(|a| !(depth > 0 && a.as_ident().is_some_and(|n| generic.contains(n))))
                .map(|a| spell_in(a, generic, depth + 1, taken))
                .collect();
            instance_spelling(&to_pascal_case(segments.last().unwrap()), &args, taken)
        }
        TypeRef::StringLiteral(s) => spelling_pascal(s),
        TypeRef::NumberLiteral(n, _) => spelling_pascal(&n.to_string()),
        TypeRef::BooleanLiteral(b) => to_pascal_case(&b.to_string()),
        TypeRef::Union(u) => u.members().iter().map(spell).collect::<Vec<_>>().join("Or"),
        TypeRef::Array(e) => format!("{}Array", spell(e)),
        TypeRef::KeyOf(t) => format!("KeyOf{}", spell_in(t, generic, depth + 1, taken)),
        TypeRef::IndexedAccess(o, i) => format!("{}{}", spell(o), spell(i)),
        other => spelling_pascal(&other.format_ts()),
    }
}

fn string_enum(name: &str, literals: &[String], source: EnumSource) -> StringEnumDecl {
    let mut rust_names: Vec<String> = literals.iter().map(|s| to_enum_variant(s)).collect();
    dedup_names(&mut rust_names);
    StringEnumDecl {
        name: name.to_string(),
        variants: literals
            .iter()
            .zip(rust_names)
            .map(|(js_value, rust_name)| StringEnumVariant {
                rust_name,
                js_value: js_value.clone(),
                doc: None,
            })
            .collect(),
        source,
    }
}

fn props_to_members(props: &[Prop], scope: ScopeId) -> Vec<Member> {
    let mut members = Vec::new();
    for p in props {
        if p.method {
            continue;
        }
        members.push(Member::Getter(GetterMember {
            scope,
            js_name: p.js_name.clone(),
            type_ref: p.type_ref.clone(),
            optional: p.optional,
            doc: p.doc.clone(),
            throws: Throws::None,
        }));
        if !p.readonly {
            members.push(Member::Setter(SetterMember {
                scope,
                js_name: p.js_name.clone(),
                type_ref: p.type_ref.clone(),
                doc: p.doc.clone(),
                slice_mode: None,
            }));
        }
    }
    members
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ir::{InterfaceClassification, Width};

    fn parse(src: &str) -> (Module, GlobalContext) {
        super::super::parse_single_source(src, None).unwrap()
    }

    fn kind<'g>(gctx: &'g GlobalContext, module: &Module, name: &str) -> &'g TypeKind {
        let id = gctx
            .scopes
            .resolve(module.file_scopes[0], name)
            .unwrap_or_else(|| panic!("no type named {name}"));
        &gctx.get_type(id).kind
    }

    fn param_type<'g>(
        gctx: &'g GlobalContext,
        module: &Module,
        func: &str,
        i: usize,
    ) -> &'g TypeRef {
        match kind(gctx, module, func) {
            TypeKind::Function(f) => &f.params[i].type_ref,
            other => panic!("{func} is {other:?}"),
        }
    }

    fn variants(kind: &TypeKind) -> Vec<&str> {
        match kind {
            TypeKind::StringEnum(e) => e.variants.iter().map(|v| v.js_value.as_str()).collect(),
            other => panic!("not a string enum: {other:?}"),
        }
    }

    fn props(kind: &TypeKind) -> Vec<(&str, bool, bool)> {
        let TypeKind::Interface(i) = kind else {
            panic!("not an interface: {kind:?}");
        };
        i.members
            .iter()
            .filter_map(|m| match m {
                Member::Getter(g) => Some((
                    g.js_name.as_str(),
                    g.optional,
                    !i.members
                        .iter()
                        .any(|m| matches!(m, Member::Setter(s) if s.js_name == g.js_name)),
                )),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn exclude_and_extract_filter_literals_through_enums() {
        let (module, gctx) = parse(
            "type Unit = \"hour\" | \"minute\" | \"second\";
             type NotHour = Exclude<Unit, \"hour\">;
             type Day = Extract<Unit | \"day\", \"day\" | \"week\">;
             type None = Exclude<Unit, Unit>;
             declare function f(a: Exclude<Unit, \"hour\">, b: NonNullable<string | null | undefined>): void;",
        );
        assert_eq!(
            variants(kind(&gctx, &module, "NotHour")),
            ["minute", "second"]
        );
        assert_eq!(variants(kind(&gctx, &module, "Day")), ["day"]);
        let TypeKind::TypeAlias(none) = kind(&gctx, &module, "None") else {
            panic!("None should stay an alias");
        };
        assert_eq!(none.target, TypeRef::Never);
        assert_eq!(
            param_type(&gctx, &module, "f", 0),
            &TypeRef::ident("NotHour")
        );
        assert_eq!(param_type(&gctx, &module, "f", 1), &TypeRef::String);
    }

    #[test]
    fn exclude_and_extract_test_an_object_against_object() {
        let (module, gctx) = parse(
            "interface M { a: string }
             declare class C {}
             type Rest = Exclude<M | string, object>;
             type Maybe = M | string;
             type Call = () => void;
             declare function through(
               x: Extract<Maybe | C, object>,
               y: Exclude<Maybe | number, object>,
               z: Exclude<Maybe, object>,
               w: Exclude<Call | number, object>,
             ): void;
             declare function f(
               x: Extract<M | string, object>,
               y: Exclude<M | string, object>,
               every: Extract<M | C | number[] | [string] | (() => void) | Date, object>,
               none: Extract<\"a\" | 1 | true | string | null | undefined, object>,
               any: Extract<M | string, unknown>,
             ): void;",
        );
        let param = |i| param_type(&gctx, &module, "f", i);
        assert_eq!(param(0), &TypeRef::ident("M"));
        assert_eq!(param(1), &TypeRef::String);
        let TypeKind::TypeAlias(rest) = kind(&gctx, &module, "Rest") else {
            panic!("Rest should stay an alias");
        };
        assert_eq!(rest.target, TypeRef::String);
        let TypeRef::Union(every) = param(2) else {
            panic!("{:?}", param(2));
        };
        let [m, c, list, tuple, TypeRef::Function(_), date] = every.members() else {
            panic!("{every:?}");
        };
        let (number, string) = (TypeRef::Number, TypeRef::String);
        assert_eq!(
            [m, c, list, tuple, date],
            [
                &TypeRef::ident("M"),
                &TypeRef::ident("C"),
                &TypeRef::Array(Box::new(number)),
                &TypeRef::Tuple(vec![string]),
                &TypeRef::ident("Date"),
            ]
        );
        assert_eq!(param(3), &TypeRef::Never);
        // Through an alias too, which the lowering is left no test of.
        let through = |i| param_type(&gctx, &module, "through", i);
        let (m, c) = (TypeRef::ident("M"), TypeRef::ident("C"));
        assert_eq!(through(0), &TypeRef::union([m, c]));
        assert_eq!(
            through(1),
            &TypeRef::union([TypeRef::String, TypeRef::Number])
        );
        assert_eq!(through(2), &TypeRef::String);
        assert_eq!(through(3), &TypeRef::Number);
        assert_eq!(
            param(4),
            &TypeRef::union([TypeRef::ident("M"), TypeRef::String])
        );
    }

    #[test]
    fn an_inline_object_type_brands_a_primitive_or_type_parameter() {
        let (module, gctx) = parse(
            "type Str = string;
             type ViaStr = Str & { extra: string };
             type Branded<T> = T & { __brand: string };
             declare function f(a: Str & { c: string }, b: string & {}): void;",
        );
        let target = |name| match kind(&gctx, &module, name) {
            TypeKind::TypeAlias(a) => a.target.clone(),
            _ => panic!("{name} should stay an alias"),
        };
        assert_eq!(target("ViaStr"), TypeRef::ident("Str"));
        assert_eq!(target("Branded"), TypeRef::ident("T"));
        assert_eq!(param_type(&gctx, &module, "f", 0), &TypeRef::ident("Str"));
        assert_eq!(param_type(&gctx, &module, "f", 1), &TypeRef::String);
    }

    #[test]
    fn a_utility_that_filters_an_alias_stays_as_written() {
        let (module, gctx) = parse(
            "type Value = string | number | boolean | string[];
             declare function f(a: Exclude<Value, string[]>): void;",
        );
        let kept = param_type(&gctx, &module, "f", 0);
        assert_eq!(kept.format_ts(), "Exclude<Value, string[]>");
    }

    #[test]
    fn object_utilities_synthesise_dictionaries_or_keep_the_type() {
        let (module, gctx) = parse(
            "interface Options { name: string; size?: number; readonly fixed: boolean }
             declare function f(
               a: Partial<Options>, b: Required<Options>, c: Readonly<Options>,
               d: Pick<Options, \"name\">, e: Omit<Options, \"name\" | \"fixed\">,
               f: Partial<Pick<Options, \"size\">>, g: Partial<Omit<Options, \"fixed\">>,
             ): void;",
        );
        let at = |i| {
            param_type(&gctx, &module, "f", i)
                .as_ident()
                .unwrap()
                .to_string()
        };
        assert_eq!(at(0), "PartialOptions");
        assert_eq!(
            props(kind(&gctx, &module, "PartialOptions")),
            [
                ("name", true, false),
                ("size", true, false),
                ("fixed", true, true)
            ]
        );
        assert_eq!(
            props(kind(&gctx, &module, &at(1))),
            [
                ("name", false, false),
                ("size", false, false),
                ("fixed", false, true)
            ]
        );
        assert!(props(kind(&gctx, &module, &at(2))).iter().all(|p| p.2));
        assert_eq!(
            props(kind(&gctx, &module, &at(3))),
            [("name", false, false)]
        );
        // Each is its own spelling's, with the same members.
        assert_eq!(at(4), "OmitOptionsNameOrFixed");
        assert_eq!(props(kind(&gctx, &module, &at(4))), [("size", true, false)]);
        // `size` is already optional, so `Partial` changes nothing.
        assert_eq!(at(5), "PickOptionsSize");
        assert_eq!(props(kind(&gctx, &module, &at(5))), [("size", true, false)]);
        assert_eq!(
            props(kind(&gctx, &module, &at(6))),
            [("name", true, false), ("size", true, false)]
        );
        assert!(matches!(
            kind(&gctx, &module, "PartialOptions"),
            TypeKind::Interface(i) if i.classification == InterfaceClassification::Dictionary
        ));
    }

    #[test]
    fn utility_parents_flatten_into_the_interface() {
        let (module, gctx) = parse(
            "interface Options { name: string; size?: number }
             interface Named extends Omit<Options, \"size\"> { label?: string }
             interface Plain extends Options {}
             interface Both extends Pick<Options, \"name\">, Omit<Options, \"size\"> {}",
        );
        let TypeKind::Interface(named) = kind(&gctx, &module, "Named") else {
            unreachable!()
        };
        assert!(named.extends.is_empty());
        assert_eq!(
            props(kind(&gctx, &module, "Named")),
            [("label", true, false), ("name", false, false)]
        );
        let TypeKind::Interface(plain) = kind(&gctx, &module, "Plain") else {
            unreachable!()
        };
        assert_eq!(plain.extends.len(), 1);
        assert!(plain.members.is_empty());
        // Both parents carry `name`; it is a member once.
        assert_eq!(
            props(kind(&gctx, &module, "Both")),
            [("name", false, false)]
        );
    }

    #[test]
    fn mapped_and_indexed_types_instantiate_through_aliases() {
        let (module, gctx) = parse(
            "interface Options { name: string; size?: number }
             type Loose<T> = { [P in keyof T]?: T[P] };
             type Flags<K extends string> = { [P in K]: boolean };
             type Unit = \"hour\" | \"minute\";
             type Plural<T extends Unit> = T | { hour: \"hours\"; minute: \"minutes\" }[T];
             type Keys = keyof Options;
             declare function f(a: Loose<Options>, b: Flags<\"x\" | \"y\">, c: Plural<\"hour\">, d: Plural<Unit>, e: keyof Options): void;",
        );
        let at = |i| {
            param_type(&gctx, &module, "f", i)
                .as_ident()
                .unwrap()
                .to_string()
        };
        assert_eq!(
            props(kind(&gctx, &module, &at(0))),
            [("name", true, false), ("size", true, false)]
        );
        assert_eq!(
            props(kind(&gctx, &module, &at(1))),
            [("x", false, false), ("y", false, false)]
        );
        assert_eq!(variants(kind(&gctx, &module, &at(2))), ["hour", "hours"]);
        // At its bound the alias is its own enum, shared by `Plural<Unit>`.
        assert_eq!(at(3), "Plural");
        assert_eq!(
            variants(kind(&gctx, &module, "Plural")),
            ["hour", "minute", "hours", "minutes"]
        );
        assert_eq!(variants(kind(&gctx, &module, "Keys")), ["name", "size"]);
        // The same literal set as `Keys`, so it is `Keys`.
        assert_eq!(at(4), "Keys");
        // Unbound, `Loose` can't evaluate and erases as before.
        let TypeKind::TypeAlias(loose) = kind(&gctx, &module, "Loose") else {
            panic!("Loose should stay an alias");
        };
        assert!(matches!(loose.target, TypeRef::Unresolved(_)));
    }

    #[test]
    fn projections_keep_what_each_literal_maps_to() {
        let src = "type Unit = \"hour\" | \"minute\";
             type Plural<T extends Unit> = T | { hour: \"hours\"; minute: \"minutes\" }[T];
             interface Rounding<U extends Unit> { smallestUnit?: Plural<U> }";
        let (module, gctx) = parse(src);
        let TypeKind::Interface(rounding) = kind(&gctx, &module, "Rounding") else {
            unreachable!()
        };
        let Member::Getter(g) = &rounding.members[0] else {
            unreachable!()
        };
        let kept = TypeRef::generic("Plural", vec![TypeRef::ident("U")]);
        assert_eq!(g.type_ref, kept);
        let p = &gctx.projections[&(rounding.body_scope, kept.format_ts())];
        assert_eq!(p.param, "U");
        let literals: Vec<(&str, Vec<&str>)> = p
            .literals
            .iter()
            .map(|(l, to)| (l.as_str(), to.iter().map(String::as_str).collect()))
            .collect();
        assert_eq!(
            literals,
            [
                ("hour", vec!["hour", "hours"]),
                ("minute", vec!["minute", "minutes"])
            ]
        );
    }

    #[test]
    fn unevaluable_types_keep_their_old_lowering() {
        let (module, gctx) = parse(
            "declare class Widget { size: number; render(): void }
             declare function f<T>(a: Partial<Widget>, b: keyof T, c: Partial<T>): void;",
        );
        assert_eq!(
            param_type(&gctx, &module, "f", 0),
            &TypeRef::ident("Widget")
        );
        assert!(matches!(
            param_type(&gctx, &module, "f", 1),
            TypeRef::Unresolved(_)
        ));
        assert_eq!(param_type(&gctx, &module, "f", 2), &TypeRef::ident("T"));
        let rendered = gctx.diagnostics.render(false);
        assert_eq!(
            rendered.matches("could not be evaluated").count(),
            3,
            "{rendered}"
        );
    }

    #[test]
    fn utilities_read_an_alias_evaluated() {
        let (module, gctx) = parse(
            "type Unit = \"hour\" | \"minute\" | \"second\";
             type Minute = Exclude<Unit, \"hour\" | \"second\">;
             type NotMinute = Exclude<Unit, Minute>;
             type Keys = Exclude<keyof Options, \"fixed\">;
             interface Options { name: string; size?: number; readonly fixed: boolean }
             declare function f(a: Exclude<Minute, \"minute\">, b: Pick<Options, Keys>): void;",
        );
        assert_eq!(
            variants(kind(&gctx, &module, "NotMinute")),
            ["hour", "second"]
        );
        assert_eq!(param_type(&gctx, &module, "f", 0), &TypeRef::Never);
        assert_eq!(
            props(kind(&gctx, &module, "PickOptionsKeys")),
            [("name", false, false), ("size", true, false)]
        );
    }

    #[test]
    fn dictionaries_capturing_a_type_parameter_are_generic_over_it() {
        let (module, gctx) = parse(
            "interface Box<T> { value: T; label: string }
             interface Holder<T> { partial: Partial<Box<T>> }",
        );
        let TypeKind::Interface(holder) = kind(&gctx, &module, "Holder") else {
            unreachable!()
        };
        let Member::Getter(g) = &holder.members[0] else {
            unreachable!()
        };
        assert_eq!(
            g.type_ref,
            TypeRef::Reference {
                segments: vec!["PartialBox".into()],
                generic_args: vec![TypeRef::ident("T")],
            }
        );
        let TypeKind::Interface(dict) = kind(&gctx, &module, "PartialBox") else {
            unreachable!()
        };
        assert_eq!(dict.type_params.len(), 1);
        assert_eq!(dict.type_params[0].name, "T");
        assert_eq!(
            gctx.scopes.resolve_binding(dict.body_scope, "T"),
            Some(Binding::TypeParam)
        );
    }

    #[test]
    fn indexed_access_on_an_optional_property_admits_undefined() {
        let (module, gctx) = parse(
            "interface Options { name: string; size?: number; note: string | undefined }
             type Strict = { [P in keyof Options]-?: Options[P] };
             declare function f(a: Options[\"size\"], b: Options[\"name\"], c: Required<Options>): void;",
        );
        assert_eq!(
            param_type(&gctx, &module, "f", 0),
            &TypeRef::union([TypeRef::Number, TypeRef::Undefined])
        );
        assert_eq!(param_type(&gctx, &module, "f", 1), &TypeRef::String);
        let TypeKind::Interface(strict) = kind(&gctx, &module, "Strict") else {
            unreachable!()
        };
        let getter = |name: &str| {
            strict.members.iter().find_map(|m| match m {
                Member::Getter(g) if g.js_name == name => Some((g.type_ref.clone(), g.optional)),
                _ => None,
            })
        };
        assert_eq!(getter("size"), Some((TypeRef::Number, false)));
        assert_eq!(
            getter("note"),
            Some((TypeRef::union([TypeRef::String, TypeRef::Undefined]), false))
        );
        // `Required` evaluates to the members `Strict` was promoted with,
        // under its own spelling.
        assert_eq!(
            param_type(&gctx, &module, "f", 2),
            &TypeRef::ident("RequiredOptions")
        );
        assert_eq!(
            props(kind(&gctx, &module, "RequiredOptions")),
            props(kind(&gctx, &module, "Strict"))
        );
    }

    #[test]
    fn an_instantiation_keeps_its_short_name_at_each_use() {
        let (module, gctx) = parse(
            "interface DateLikeObject { year?: number; day?: number; calendar?: string }
             type PartialLike<T extends object> = {
                 [P in Exclude<keyof T, \"calendar\">]?: T[P] | undefined;
             };
             declare function f(a: PartialLike<DateLikeObject>): void;
             declare function g(b: PartialLike<DateLikeObject>): void;",
        );
        let short = TypeRef::ident("PartialDateLikeObject");
        assert_eq!(param_type(&gctx, &module, "f", 0), &short);
        assert_eq!(param_type(&gctx, &module, "g", 0), &short);
    }

    #[test]
    fn an_argument_filling_the_alias_role_replaces_it() {
        let name = |alias: &str, args: &[&str]| {
            let args: Vec<String> = args.iter().map(|a| a.to_string()).collect();
            instance_spelling(alias, &args, None)
        };
        assert_eq!(
            name("PartialTemporalLike", &["ZonedDateTimeLikeObject"]),
            "PartialZonedDateTimeLikeObject"
        );
        assert_eq!(
            name("PluralizeUnit", &["DayOrTimeUnit"]),
            "PluralizeDayOrTimeUnit"
        );
        // No role word in the argument, a one-word alias, several arguments.
        assert_eq!(
            name("PartialTemporalLike", &["Options"]),
            "PartialTemporalLikeOptions"
        );
        assert_eq!(name("Plural", &["DayOrTimeUnit"]), "PluralDayOrTimeUnit");
        assert_eq!(
            name("PickUnit", &["TimeUnit", "Hour"]),
            "PickUnitTimeUnitHour"
        );
        // A short name a declaration already has keeps the full spelling.
        let used = Used::from_iter(["PluralizeTimeUnit"]);
        let short = RefCell::new(HashMap::new());
        let taken = Some(Taken {
            used: &used,
            short: &short,
        });
        assert_eq!(
            instance_spelling("PluralizeUnit", &["TimeUnit".to_string()], taken),
            "PluralizeUnitTimeUnit"
        );
        // Another instantiation's short name does too.
        let args = ["DayLikeObject".to_string()];
        assert_eq!(
            instance_spelling("PartialTemporalLike", &args, taken),
            "PartialDayLikeObject"
        );
        assert_eq!(
            instance_spelling("PartialOtherLike", &args, taken),
            "PartialOtherLikeDayLikeObject"
        );
    }

    #[test]
    fn a_mapped_type_with_its_source_members_is_its_source() {
        let (module, gctx) = parse(
            r#"
            type Loose<T extends object> = { [P in Exclude<keyof T, "id">]?: T[P] | undefined };
            interface Times { hour?: number | undefined; minute?: number }
            interface Ids { id: string; hour?: number }
            declare function f(a: Loose<Times>, b: Loose<Ids>): void;
            "#,
        );
        assert_eq!(param_type(&gctx, &module, "f", 0), &TypeRef::ident("Times"));
        assert_eq!(
            param_type(&gctx, &module, "f", 1),
            &TypeRef::ident("LooseIds")
        );
    }
    #[test]
    fn keyof_a_utility_synthesises_no_stray_dictionary() {
        // The mapped type over `keyof Omit<T, "id">` is no declared
        // interface, so the shape-reuse check must not evaluate it: that
        // would synthesise the `Omit` result under an empty name.
        let (module, gctx) = parse(
            "interface Ids { id: string; a: number; }
             type M<T> = { [K in keyof Omit<T, \"id\">]?: T[K] };
             declare function f(m: M<Ids>): void;",
        );
        let names: Vec<String> = module
            .types
            .iter()
            .filter_map(|&id| super::super::binding_name(&gctx.get_type(id).kind))
            .collect();
        assert!(!names.iter().any(String::is_empty), "{names:?}");
        assert_eq!(names, ["Ids", "M", "f", "MIds"], "{names:?}");
        assert_eq!(props(kind(&gctx, &module, "MIds")), [("a", true, false)]);
    }

    fn declared(gctx: &GlobalContext, module: &Module) -> Vec<String> {
        module
            .types
            .iter()
            .filter_map(|&id| super::super::binding_name(&gctx.get_type(id).kind))
            .collect()
    }

    #[test]
    fn a_spelling_names_a_type_by_its_words() {
        let (module, gctx) = parse(
            r#"declare class A {}
            interface D { a: A; b?: A }
            interface HelloWorldBinding { get(): Promise<{ value: string; ms?: number }>; }
            declare function g(
              a: NonNullable<"a" | "b.c" | null>,
              b: Exclude<"text/plain" | "a:b" | "c", "c">,
            ): void;
            declare function f(a: Promise<(...rest: Partial<D>[]) => A>): void;
            declare function t(a: Promise<[Partial<D>, string]>): void;"#,
        );
        let names = declared(&gctx, &module);
        for name in &names {
            assert!(ts_gen_abi::text::is_ident(name), "{name} of {names:?}");
        }
        let at = |i| param_type(&gctx, &module, "g", i).as_ident().unwrap();
        assert_eq!(at(0), "NonNullableAOrBCOrNull");
        assert_eq!(variants(kind(&gctx, &module, at(0))), ["a", "b.c"]);
        assert_eq!(at(1), "ExcludeTextPlainOrABOrCC");
        assert_eq!(variants(kind(&gctx, &module, at(1))), ["text/plain", "a:b"]);
        // A literal with no word is its symbols spelled out, or `Empty`.
        let literals = TypeRef::union([
            TypeRef::StringLiteral("*".into()),
            TypeRef::StringLiteral(String::new()),
            TypeRef::NumberLiteral(1.5, Width::default()),
        ]);
        assert_eq!(spell(&literals), "StarOrEmptyOr15");
        // A type with no spelling of its own is the words of its text.
        assert_eq!(
            props(kind(&gctx, &module, "PromiseValueStringMsNumber")),
            [("value", false, false), ("ms", true, false)]
        );
        // A utility inside one is named by its own spelling.
        assert_eq!(
            props(kind(&gctx, &module, "PartialD")),
            [("a", true, false), ("b", true, false)]
        );
        assert!(!names
            .iter()
            .any(|n| n.starts_with("Promise") && n.contains("PartialD")));
    }

    #[test]
    fn two_spellings_of_the_same_words_are_two_types() {
        let (module, gctx) = parse(
            r#"declare function g(
              a: NonNullable<"b.c" | "d" | null>,
              b: NonNullable<"b-c" | "d" | null>,
              c: NonNullable<"b.c" | "d" | null>,
            ): void;
            interface I {
              x(): Promise<{ "a.b": string }>;
              y(): Promise<{ "a-b": string }>;
              z(): Promise<{ a: number }>;
            }"#,
        );
        let at = |i| param_type(&gctx, &module, "g", i).as_ident().unwrap();
        assert_eq!(at(0), "NonNullableBCOrDOrNull");
        assert_eq!(at(1), "NonNullableBCOrDOrNull2");
        assert_eq!(at(2), at(0));
        assert_eq!(variants(kind(&gctx, &module, at(0))), ["b.c", "d"]);
        assert_eq!(variants(kind(&gctx, &module, at(1))), ["b-c", "d"]);
        let names = declared(&gctx, &module);
        for name in ["PromiseABString", "PromiseABString2", "PromiseANumber"] {
            assert!(names.iter().any(|n| n == name), "{name} of {names:?}");
        }
    }

    /// The names `src` declares, then those evaluation adds.
    fn declares(src: &str) -> Vec<String> {
        let (module, gctx) = parse(src);
        let name = |&id| super::super::binding_name(&gctx.get_type(id).kind);
        module.types.iter().filter_map(name).collect()
    }

    #[test]
    fn an_evaluation_is_one_dictionary_whichever_declaration_writes_it() {
        let src = "declare class A {}
             interface D { a: A; b?: A }
             declare function f(x: Partial<D>): void;
             declare function g(): Partial<D>[];
             declare function h(): Promise<Partial<D>>;
             type S = () => Partial<D>;
             declare class C { lead(x: () => Partial<D>): void; lead_s(x: S): void; }
             interface I { p: Partial<D>[]; q: A; }
             declare function k(): I[\"q\"];";
        assert_eq!(
            declares(src),
            ["A", "D", "f", "g", "h", "S", "C", "I", "k", "PartialD"]
        );
        let (module, gctx) = parse(src);
        let partial = TypeRef::ident("PartialD");
        let TypeKind::Function(g) = kind(&gctx, &module, "g") else {
            panic!()
        };
        assert_eq!(g.return_type, TypeRef::Array(Box::new(partial.clone())));
        let TypeKind::TypeAlias(s) = kind(&gctx, &module, "S") else {
            panic!()
        };
        let TypeKind::Class(c) = kind(&gctx, &module, "C") else {
            panic!()
        };
        let Member::Method(lead) = &c.members[0] else {
            panic!()
        };
        assert_eq!(lead.params[0].type_ref, s.target);
        let TypeRef::Function(sig) = &s.target else {
            panic!()
        };
        assert_eq!(*sig.return_type, partial);
    }

    #[test]
    fn a_utility_in_an_alias_is_named_at_the_alias_arguments() {
        let options = "interface Options { name: string; size?: number }
             type Opt<T> = Partial<T>[];
             interface Gen<T> { p: Partial<T>; q: string }";
        let uses = [
            "declare function f(x: Opt<Options>): void;",
            "declare function g(x: Partial<Options>): void;",
            "declare function h(x: Gen<Options>[\"p\"]): void;",
        ];
        for first in 0..uses.len() {
            let mut uses = uses.to_vec();
            uses.rotate_left(first);
            let names = declares(&format!("{options}\n{}", uses.join("\n")));
            assert_eq!(names.last().unwrap(), "PartialOptions");
            assert_eq!(names.len(), 7, "{names:?}");
        }
        // A parameter of the use site the dictionary stays generic over is
        // left out of its name there too.
        let boxed = "interface Box<T> { value: T; label: string }
             type Opt<U> = Partial<U>[];";
        let uses = [
            "interface Holder<T> { partial: Opt<Box<T>> }",
            "interface Direct<T> { direct: Partial<Box<T>> }",
        ];
        for uses in [[uses[0], uses[1]], [uses[1], uses[0]]] {
            let names = declares(&format!("{boxed}\n{}", uses.join("\n")));
            assert_eq!(names[4..], ["PartialBox"], "{names:?}");
        }
    }

    #[test]
    fn evaluations_with_the_same_members_are_each_named_for_their_spelling() {
        let options = "interface Options { name: string; size?: number; readonly fixed: boolean }";
        let omit = "declare function a(x: Omit<Options, \"fixed\">): void;";
        let pick = "declare function b(y: Pick<Options, \"name\" | \"size\">): void;";
        assert_eq!(
            declares(&format!("{options}\n{omit}\n{pick}")),
            [
                "Options",
                "a",
                "b",
                "OmitOptionsFixed",
                "PickOptionsNameOrSize"
            ]
        );
        assert_eq!(
            declares(&format!("{options}\n{pick}\n{omit}")),
            [
                "Options",
                "b",
                "a",
                "PickOptionsNameOrSize",
                "OmitOptionsFixed"
            ]
        );
        // Nor is one an alias's for having its members, or a mapped type's.
        assert_eq!(
            declares(&format!(
                "{options}\n{omit}\n{pick}
                 type Frozen<T> = {{ readonly [P in keyof T]: T[P] }};
                 interface Point {{ x: number; y: number }}
                 declare function c(z: Frozen<Point>[], w: () => Readonly<Point>): void;
                 type Sized = Omit<Options, \"fixed\">;"
            )),
            [
                "Options",
                "a",
                "b",
                "Frozen",
                "Point",
                "c",
                "Sized",
                "OmitOptionsFixed",
                "PickOptionsNameOrSize",
                "FrozenPoint",
                "ReadonlyPoint"
            ]
        );
    }

    #[test]
    fn an_inline_object_type_is_its_own_declarations() {
        // Named for where it's written, it isn't an unrelated
        // declaration's type, nor an evaluation's.
        assert_eq!(
            declares(
                "type Classified = { score?: number; label?: string }[];
                 type Detected = { score?: number; label?: string }[];
                 interface Result { score: number; label: string }
                 declare function f(x: Partial<Result>): void;
                 interface Both { one: { id: string }; other: { id: string } }"
            ),
            [
                "Classified",
                "Detected",
                "Result",
                "f",
                "Both",
                "ClassifiedItem",
                "DetectedItem",
                "PartialResult",
                "BothOne"
            ]
        );
    }

    #[test]
    fn reading_one_property_declares_nothing_for_the_others() {
        let class = "declare class A {} interface D { a: A; b?: A }";
        let holder = "interface I { p: Partial<D>[]; inline: { x: string }[]; q: A; }";
        let reader = "declare function k(): I[\"q\"];";
        assert_eq!(
            declares(&format!("{class}\n{holder}\n{reader}")),
            ["A", "D", "I", "k", "PartialD", "IInline"]
        );
        assert_eq!(
            declares(&format!("{class}\n{reader}\n{holder}")),
            ["A", "D", "k", "I", "PartialD", "IInline"]
        );
        // A property read at an argument is a type of the reader's, which
        // only the property read declares.
        let generic = "interface Box<T> { p: { v: T }[]; q: { w: T }; r: Partial<D> }";
        assert_eq!(
            declares(&format!(
                "{class}\n{generic}\ndeclare function k(): Box<string>[\"q\"];"
            )),
            ["A", "D", "Box", "k", "BoxP", "BoxQ", "PartialD", "BoxQ2"]
        );
        // Nor do the keys of a type declare its properties' types.
        assert_eq!(
            declares(&format!(
                "{class}\n{generic}
                 declare function k(): keyof Box<string>;
                 declare function o(): Omit<Box<string>, \"p\" | \"r\">;"
            )),
            [
                "A",
                "D",
                "Box",
                "k",
                "o",
                "BoxP",
                "BoxQ",
                "PartialD",
                "BoxQ2",
                "KeyOfBoxString",
                "OmitBoxStringPOrR"
            ]
        );
    }
}
