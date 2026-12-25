//! `--annotate`: layer `@tw-abi`, `@throws`, `{@slice}`, `@retype` and `@tw-feature` tags and `readonly` from a side `.d.ts`
//! onto declarations of the main input, matched by declaration and
//! member name. Upstream declaration files carry no such tags, and
//! editing a vendored copy does not survive an upgrade; a side file that
//! re-declares only the annotated members does.

use crate::context::{GlobalContext, TypeId};
use crate::ir::{
    AbiScalar, FunctionDecl, Member, Module, ModuleContext, Param, Throws, TypeKind, TypeParam,
    TypeRef,
};
use crate::parse::docs::Stated;
use crate::parse::scope::ScopeArena;

/// Apply every tag found in `annotations` to the matching declarations
/// of `module`. Returns one message per declaration, member or
/// parameter named in the side file that `module` lacks.
pub fn apply(
    gctx: &mut GlobalContext,
    module: &Module,
    annotations: &Module,
    agctx: &GlobalContext,
) -> Vec<String> {
    let mut errors = Vec::new();
    gctx.reads.annotated_by(&agctx.reads);
    // A `@retype` member's type is the input's, with the queries it writes.
    gctx.scopes.note_queries_of(&agctx.scopes);
    // What the side file's parse declares for a member's evaluated type
    // is no declaration of the side file's.
    let written = annotations
        .types
        .iter()
        .filter(|aid| !agctx.evaluated_type_ids.contains(aid));
    for &aid in written {
        let adecl = agctx.get_type(aid);
        let at = &adecl.module_context;
        // A function's are each overload's, which `apply_function` states.
        let features = match &adecl.kind {
            TypeKind::Function(_) => Vec::new(),
            _ => Stated::of(&adecl.doc).features,
        };
        if !features.is_empty() {
            match find_like(gctx, module, at, &adecl.kind) {
                Ok(id) => state_features(&mut gctx.get_type_mut(id).doc, &features),
                Err(e) => {
                    errors.push(e);
                    continue;
                }
            }
        }
        let (name, members, type_params) = match &adecl.kind {
            TypeKind::Class(c) => (&c.name, &c.members, &c.type_params),
            TypeKind::Interface(i) => (&i.name, &i.members, &i.type_params),
            TypeKind::Function(f) => {
                apply_function(
                    gctx,
                    module,
                    at,
                    &agctx.scopes,
                    adecl.doc.as_deref(),
                    f,
                    &mut errors,
                );
                continue;
            }
            // An alias carries no members; only its type-parameter
            // defaults can be overridden (`RequestInfo<…, Cf = …>`).
            // This is its only lookup, so it reports a missing or
            // ambiguous name itself (`apply_members` does for the rest).
            TypeKind::TypeAlias(a) if a.type_params.iter().any(|tp| tp.default.is_some()) => {
                match find_decl(gctx, module, at, &a.name) {
                    Ok(_) => apply_type_param_defaults(
                        gctx,
                        module,
                        at,
                        &a.name,
                        &a.type_params,
                        &mut errors,
                    ),
                    Err(e) => errors.push(e),
                }
                continue;
            }
            // A declaration of another kind states its features alone,
            // and a namespace nothing of what it declares.
            other
                if !features.is_empty()
                    && !matches!(other, TypeKind::Namespace(n) if !n.declarations.is_empty()) =>
            {
                continue
            }
            // The side file is a curated list: a declaration this pass
            // cannot carry tags for must not be silently skipped.
            other => {
                let name = crate::parse::declaration_name(other).unwrap_or_default();
                errors.push(format!(
                    "`{name}`: only classes, interfaces and functions can be annotated \
                     (namespaces, modules, aliases and variables are not scoped yet)"
                ));
                continue;
            }
        };
        // A type the side file tags may be one with no members to match:
        // an enum, an alias.
        if features.is_empty() || !members.is_empty() {
            apply_members(gctx, module, at, &agctx.scopes, name, members, &mut errors);
        }
        apply_type_param_defaults(gctx, module, at, name, type_params, &mut errors);
    }
    // A member keyed by a symbol is held apart from its declaration's
    // members, the input's too, so no tag of a side one reaches it.
    let mut keyed: Vec<String> = agctx
        .scopes
        .symbol_members_by_owner()
        .filter_map(|(owner, m)| {
            let (name, doc, throws) = match m {
                Member::Getter(g) => (&g.js_name, &g.doc, &Throws::None),
                Member::StaticGetter(g) => (&g.js_name, &g.doc, &Throws::None),
                Member::Method(m) => (&m.js_name, &m.doc, &m.throws),
                Member::StaticMethod(m) => (&m.js_name, &m.doc, &m.throws),
                _ => return None,
            };
            let tagged = *throws != Throws::None || doc.as_deref().is_some_and(|d| d.contains('@'));
            tagged.then(|| {
                format!("`{owner}.{name}`: a member keyed by a symbol cannot be annotated")
            })
        })
        .collect();
    keyed.sort();
    keyed.dedup();
    errors.extend(keyed);
    // A module's features are those of each of its blocks, so its first
    // takes the side file's.
    for specifier in agctx.scopes.module_specifiers() {
        let blocks = agctx.scopes.module_docs(specifier).iter();
        let features: Vec<String> = blocks.flat_map(|doc| Stated::of(doc).features).collect();
        if features.is_empty() {
            continue;
        }
        match gctx.scopes.module_doc_mut(specifier) {
            Some(doc) => state_features(doc, &features),
            None => errors.push(format!("no `declare module \"{specifier}\"` block")),
        }
    }
    errors
}

/// Add `features` to what `doc` states.
fn state_features(doc: &mut Option<String>, features: &[String]) {
    let mut stated = Stated::of(doc);
    for f in features {
        stated.feature(f);
    }
    *doc = stated.onto(doc);
}

/// Every side declaration of a function applies to every input
/// declaration of it, as side method overloads do in `apply_members`.
fn apply_function(
    gctx: &mut GlobalContext,
    module: &Module,
    at: &ModuleContext,
    scopes: &ScopeArena,
    doc: Option<&str>,
    f: &FunctionDecl,
    errors: &mut Vec<String>,
) {
    let side: Vec<Overlay<'_>> = std::iter::once(Overlay {
        own: scalar_leaf(&f.return_type),
        retype: retype(doc, &f.return_type),
        params: &f.params,
        throws: &f.throws,
        nullish: scopes.is_nullish(f.body_scope, &f.js_name),
        doc: errors_section(doc),
        features: Stated::split(doc).1.features,
    })
    .chain(f.overloads.iter().map(|o| Overlay {
        own: scalar_leaf(&o.return_type),
        retype: retype(o.doc.as_deref(), &o.return_type),
        params: &o.params,
        throws: &o.throws,
        nullish: scopes.is_nullish(o.body_scope, &f.js_name),
        doc: errors_section(o.doc.as_deref()),
        features: Stated::of(&o.doc).features,
    }))
    .filter(|o| !o.is_empty())
    .collect();
    if side.is_empty() {
        return;
    }
    let id = match find_decl(gctx, module, at, &f.js_name) {
        Ok(id) => id,
        Err(e) => {
            errors.push(e);
            return;
        }
    };
    let target = gctx.get_type_mut(id);
    let TypeKind::Function(func) = &mut target.kind else {
        errors.push(format!("`{}` is not a function", f.js_name));
        return;
    };
    for (i, mut overlay) in side.into_iter().enumerate() {
        if i > 0 {
            overlay.doc = None;
        }
        let (mut found, mut mismatched) = (Vec::new(), Vec::new());
        let (mut returns_ok, mut return_mismatches) = (false, Vec::new());
        let targets = std::iter::once((
            &mut func.return_type,
            &mut func.params,
            &mut func.throws,
            &mut target.doc,
        ))
        .chain(
            func.overloads
                .iter_mut()
                .map(|o| (&mut o.return_type, &mut o.params, &mut o.throws, &mut o.doc)),
        );
        for (ret, params, throws, doc) in targets {
            overlay.apply_retype(ret);
            match overlay.apply_return(ret) {
                Some(m) => return_mismatches.push(m),
                None => returns_ok = true,
            }
            overlay.apply_params(params, &mut found, &mut mismatched);
            overlay.apply_throws(throws);
            overlay.apply_doc(doc);
            state_features(doc, &overlay.features);
        }
        for p in overlay.missing_params(&found) {
            errors.push(format!("`{}` has no parameter `{p}`", f.js_name));
        }
        if overlay.own.is_some() && !returns_ok {
            mismatched.extend(return_mismatches);
        }
        mismatched.dedup();
        for m in mismatched {
            errors.push(format!("`{}`: {m}", f.js_name));
        }
    }
}

/// A side declaration's type-parameter defaults replace the input's, by
/// parameter name. The input's default is a TypeScript choice that may
/// erase (`RequestInfo<…, Cf = CfProperties<…>>`, a union of the incoming
/// and outgoing shapes); the side file picks the one an alias expands
/// with (`Cf = IncomingRequestCfProperties<CfHostMetadata>`). Only
/// parameters that declare a default in the side file are touched.
fn apply_type_param_defaults(
    gctx: &mut GlobalContext,
    module: &Module,
    at: &ModuleContext,
    name: &str,
    side: &[TypeParam],
    errors: &mut Vec<String>,
) {
    if side.iter().all(|tp| tp.default.is_none()) {
        return;
    }
    let Ok(id) = find_decl(gctx, module, at, name) else {
        return;
    };
    let targets: &mut Vec<TypeParam> = match &mut gctx.get_type_mut(id).kind {
        TypeKind::Class(c) => &mut c.type_params,
        TypeKind::Interface(i) => &mut i.type_params,
        TypeKind::DiscriminatedUnion(d) => &mut d.type_params,
        TypeKind::TypeAlias(a) => &mut a.type_params,
        _ => return,
    };
    for tp in side.iter().filter(|tp| tp.default.is_some()) {
        match targets.iter_mut().find(|t| t.name == tp.name) {
            Some(target) => target.default = tp.default.clone(),
            None => errors.push(format!("`{name}` has no type parameter `{}`", tp.name)),
        }
    }
}

/// The input declaration a side name targets, declared `at` the global
/// scope or a module: the one TypeScript would merge it with there, or
/// else the one declaration of the name in any module.
pub(crate) fn find_decl(
    gctx: &GlobalContext,
    module: &Module,
    at: &ModuleContext,
    name: &str,
) -> Result<TypeId, String> {
    find(gctx, module, at, name, |kind| {
        matches!(
            kind,
            TypeKind::Class(_)
                | TypeKind::Interface(_)
                | TypeKind::DiscriminatedUnion(_)
                | TypeKind::TypeAlias(_)
                | TypeKind::Function(_)
        )
    })
}

/// What a name declares, of the meanings a TypeScript name has apart.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum Space {
    Type,
    Function,
    Variable,
    Namespace,
}

pub(crate) fn space(kind: &TypeKind) -> Space {
    match kind {
        TypeKind::Function(_) => Space::Function,
        TypeKind::Variable(_) => Space::Variable,
        TypeKind::Namespace(_) => Space::Namespace,
        _ => Space::Type,
    }
}

/// The input declaration a side declaration of `kind` names: the type of
/// its name, of any kind (an interface names an enum too), or the
/// function, variable or namespace.
pub(crate) fn find_like(
    gctx: &GlobalContext,
    module: &Module,
    at: &ModuleContext,
    kind: &TypeKind,
) -> Result<TypeId, String> {
    let name = crate::parse::binding_name(kind).unwrap_or_default();
    find(gctx, module, at, &name, |k| space(k) == space(kind))
}

/// Every input declaration named `name`: one of each meaning it has.
pub(crate) fn find_named(
    gctx: &GlobalContext,
    module: &Module,
    at: &ModuleContext,
    name: &str,
) -> Result<Vec<TypeId>, String> {
    let mut found = Vec::new();
    for s in [
        Space::Type,
        Space::Function,
        Space::Variable,
        Space::Namespace,
    ] {
        let declared = declared(gctx, module, at, name, |k| space(k) == s);
        if !declared.is_empty() {
            found.push(one(name, &declared)?);
        }
    }
    if found.is_empty() {
        return Err(format!("no declaration named `{name}`"));
    }
    Ok(found)
}

fn find(
    gctx: &GlobalContext,
    module: &Module,
    at: &ModuleContext,
    name: &str,
    is: impl Fn(&TypeKind) -> bool,
) -> Result<TypeId, String> {
    one(name, &declared(gctx, module, at, name, is))
}

/// The declarations `name` has `at` its module, or else in every module.
fn declared(
    gctx: &GlobalContext,
    module: &Module,
    at: &ModuleContext,
    name: &str,
    is: impl Fn(&TypeKind) -> bool,
) -> Vec<TypeId> {
    let named = |id: &TypeId| {
        let kind = &gctx.get_type(*id).kind;
        is(kind) && crate::parse::binding_name(kind).as_deref() == Some(name)
    };
    let all: Vec<TypeId> = module.types.iter().copied().filter(named).collect();
    let own = all.iter().copied();
    let own: Vec<TypeId> = own
        .filter(|id| gctx.get_type(*id).module_context == *at)
        .collect();
    match own.is_empty() {
        true => all,
        false => own,
    }
}

fn one(name: &str, declared: &[TypeId]) -> Result<TypeId, String> {
    match declared {
        [] => Err(format!("no declaration named `{name}`")),
        [id] => Ok(*id),
        _ => Err(format!(
            "`{name}` names {} declarations of other modules; a side file names one in a \
             `declare module` block of its own",
            declared.len()
        )),
    }
}

/// The tags one side-file member carries onto its targets.
struct Overlay<'a> {
    /// `@retype`: the side member's own type replaces the property type or
    /// callable return, for an input type that erases what the API
    /// produces (`get body(): ReadableStream | null` of bytes).
    retype: Option<&'a TypeRef>,
    /// `@tw-abi <type>`: the property type or callable return.
    own: Option<AbiScalar>,
    /// Parameters, of which only `@tw-abi`-tagged ones are applied.
    params: &'a [Param],
    throws: &'a Throws,
    /// `@tw-nullish`: the target's `null` reads as `undefined`.
    nullish: bool,
    /// The `## Errors` section `@throws` renders in the side doc, appended
    /// to the target's doc. The side description is not carried over: a
    /// member copied from upstream would repeat the input's.
    doc: Option<&'a str>,
    /// `@tw-feature <name>`: features the target is part of.
    features: Vec<String>,
}

/// The side member's own type when its doc carries a `@retype` line (an
/// unknown tag the renderer passes through).
fn retype<'a>(doc: Option<&str>, own: &'a TypeRef) -> Option<&'a TypeRef> {
    doc.is_some_and(|doc| doc.lines().any(|l| l.trim() == "@retype"))
        .then_some(own)
}

impl Overlay<'_> {
    fn is_empty(&self) -> bool {
        !self.nullish
            && self.own.is_none()
            && self.retype.is_none()
            && !self.params.iter().any(is_tagged)
            && matches!(self.throws, Throws::None)
            && self.doc.is_none_or(|d| d.trim().is_empty())
            && self.features.is_empty()
    }

    /// The mismatch message when the input's leaf cannot carry the
    /// scalar; the side file's own type does not vouch for it.
    fn apply_return(&self, ty: &mut TypeRef) -> Option<String> {
        if self.nullish {
            *ty = ty.nullish();
        }
        let scalar = self.own?;
        match ty.with_overlaid_abi_scalar(scalar) {
            Some(forced) => {
                *ty = forced;
                None
            }
            None => Some(mismatch(scalar, "type", ty)),
        }
    }

    /// Names that matched are pushed to `found`; a tag is only an error
    /// when no overload of the group carries the parameter.
    fn apply_params(
        &self,
        targets: &mut [Param],
        found: &mut Vec<String>,
        mismatched: &mut Vec<String>,
    ) {
        if self.nullish {
            for tp in targets.iter_mut() {
                tp.type_ref = tp.type_ref.nullish();
            }
        }
        for ap in self.params.iter().filter(|p| is_tagged(p)) {
            if let Some(tp) = targets.iter_mut().find(|tp| tp.name == ap.name) {
                if let Some(scalar) = scalar_leaf(&ap.type_ref) {
                    match tp.type_ref.with_overlaid_abi_scalar(scalar) {
                        Some(forced) => tp.type_ref = forced,
                        None => mismatched.push(mismatch(
                            scalar,
                            &format!("parameter `{}`", ap.name),
                            &tp.type_ref,
                        )),
                    }
                }
                if let Some(hint) = ap.slice_mode {
                    tp.slice_mode = Some(hint);
                    if let Some(widened) = hint.widen_bare_typed_array(&tp.type_ref) {
                        tp.type_ref = widened;
                    }
                }
                if !found.contains(&ap.name) {
                    found.push(ap.name.clone());
                }
            }
        }
    }

    fn apply_retype(&self, ty: &mut TypeRef) {
        if let Some(side) = self.retype {
            *ty = side.clone();
        }
    }

    fn apply_throws(&self, throws: &mut Throws) {
        if !matches!(self.throws, Throws::None) {
            *throws = self.throws.clone();
        }
    }

    fn apply_doc(&self, doc: &mut Option<String>) {
        let Some(extra) = self.doc.map(str::trim).filter(|d| !d.is_empty()) else {
            return;
        };
        *doc = Some(match doc.take().filter(|d| !d.trim().is_empty()) {
            Some(d) => format!("{}\n\n{extra}", d.trim_end()),
            None => extra.to_string(),
        });
    }

    fn missing_params(&self, found: &[String]) -> Vec<String> {
        self.params
            .iter()
            .filter(|p| is_tagged(p) && !found.contains(&p.name))
            .map(|p| p.name.clone())
            .collect()
    }
}

/// Whether a side parameter carries a `@tw-abi` scalar or a `{@slice}` mode.
fn is_tagged(p: &Param) -> bool {
    scalar_leaf(&p.type_ref).is_some() || p.slice_mode.is_some()
}

/// Which target members a side-file member addresses.
#[derive(PartialEq)]
enum Key<'a> {
    Property(&'a str),
    StaticProperty(&'a str),
    Method(&'a str),
    StaticMethod(&'a str),
    Constructor,
}

impl Key<'_> {
    fn describe(&self) -> String {
        match self {
            Key::Property(n) => format!("property `{n}`"),
            Key::StaticProperty(n) => format!("static property `{n}`"),
            Key::Method(n) => format!("method `{n}`"),
            Key::StaticMethod(n) => format!("static method `{n}`"),
            Key::Constructor => "constructor".to_string(),
        }
    }
}

/// Key and overlay of a side-file member; setters and index signatures
/// carry nothing (a property's tags sit on its getter).
fn side_member<'a>(m: &'a Member, scopes: &ScopeArena) -> Option<(Key<'a>, Overlay<'a>)> {
    let nullish = |scope, name: &str| scopes.is_nullish(scope, name);
    Some(match m {
        // Getters are infallible, so a side getter's `@throws` only
        // contributes its rendered doc, as it would written on the input.
        Member::Getter(g) => (
            Key::Property(&g.js_name),
            Overlay {
                own: scalar_leaf(&g.type_ref),
                retype: retype(g.doc.as_deref(), &g.type_ref),
                params: &[],
                throws: &Throws::None,
                nullish: nullish(g.scope, &g.js_name),
                doc: errors_section(g.doc.as_deref()),
                features: Stated::of(&g.doc).features,
            },
        ),
        Member::StaticGetter(g) => (
            Key::StaticProperty(&g.js_name),
            Overlay {
                own: scalar_leaf(&g.type_ref),
                retype: retype(g.doc.as_deref(), &g.type_ref),
                params: &[],
                throws: &Throws::None,
                nullish: nullish(g.scope, &g.js_name),
                doc: errors_section(g.doc.as_deref()),
                features: Stated::of(&g.doc).features,
            },
        ),
        Member::Method(m) => (
            Key::Method(&m.js_name),
            Overlay {
                own: scalar_leaf(&m.return_type),
                retype: retype(m.doc.as_deref(), &m.return_type),
                params: &m.params,
                throws: &m.throws,
                nullish: nullish(m.body_scope, &m.js_name),
                doc: errors_section(m.doc.as_deref()),
                features: Stated::of(&m.doc).features,
            },
        ),
        Member::StaticMethod(m) => (
            Key::StaticMethod(&m.js_name),
            Overlay {
                own: scalar_leaf(&m.return_type),
                retype: retype(m.doc.as_deref(), &m.return_type),
                params: &m.params,
                throws: &m.throws,
                nullish: nullish(m.body_scope, &m.js_name),
                doc: errors_section(m.doc.as_deref()),
                features: Stated::of(&m.doc).features,
            },
        ),
        Member::Constructor(c) => (
            Key::Constructor,
            Overlay {
                own: None,
                retype: None,
                params: &c.params,
                throws: &c.throws,
                nullish: nullish(c.scope, "constructor"),
                doc: errors_section(c.doc.as_deref()),
                features: Stated::of(&c.doc).features,
            },
        ),
        Member::Setter(_) | Member::StaticSetter(_) | Member::IndexSignature(_) => return None,
    })
}

/// A side property with no setter (`readonly x: T`, `get x()`) makes the
/// input's read-only. Upstream declarations drop `readonly` on runtime
/// read-only properties, whose setters then throw.
fn side_readonly(annotated: &[Member], key: &Key<'_>) -> bool {
    match key {
        Key::Property(n) => !annotated
            .iter()
            .any(|m| matches!(m, Member::Setter(s) if s.js_name == *n)),
        Key::StaticProperty(n) => !annotated
            .iter()
            .any(|m| matches!(m, Member::StaticSetter(s) if s.js_name == *n)),
        _ => false,
    }
}

fn apply_members(
    gctx: &mut GlobalContext,
    module: &Module,
    at: &ModuleContext,
    scopes: &ScopeArena,
    name: &str,
    annotated: &[Member],
    errors: &mut Vec<String>,
) {
    let id = match find_decl(gctx, module, at, name) {
        Ok(id) => id,
        Err(e) => {
            errors.push(e);
            return;
        }
    };
    let members: &mut Vec<Member> = match &mut gctx.get_type_mut(id).kind {
        TypeKind::Class(c) => &mut c.members,
        TypeKind::Interface(i) => &mut i.members,
        TypeKind::DiscriminatedUnion(d) => &mut d.members,
        _ => {
            errors.push(format!("`{name}` is not a class or interface"));
            return;
        }
    };
    // Each side overload applies to every target overload; its doc is
    // appended once per member.
    let mut seen: Vec<Key<'_>> = Vec::new();
    for (key, mut overlay) in annotated.iter().filter_map(|m| side_member(m, scopes)) {
        let readonly = side_readonly(annotated, &key);
        if overlay.is_empty() && !readonly {
            continue;
        }
        if seen.contains(&key) {
            overlay.doc = None;
        }
        if readonly {
            members.retain(|m| match (m, &key) {
                (Member::Setter(s), Key::Property(n)) => s.js_name != *n,
                (Member::StaticSetter(s), Key::StaticProperty(n)) => s.js_name != *n,
                _ => true,
            });
        }
        let mut hit = false;
        let (mut found, mut mismatched) = (Vec::new(), Vec::new());
        // Overloads may differ in return type (`delete(key): boolean`,
        // `delete(keys): number`); a return tag applies to those that can
        // carry it and is an error only when none can.
        let (mut returns_ok, mut return_mismatches) = (false, Vec::new());
        let mut on_return = |m: Option<String>| match m {
            Some(m) => return_mismatches.push(m),
            None => returns_ok = true,
        };
        for m in members.iter_mut() {
            match (m, &key) {
                (Member::Getter(t), Key::Property(n)) if t.js_name == *n => {
                    hit = true;
                    overlay.apply_retype(&mut t.type_ref);
                    mismatched.extend(overlay.apply_return(&mut t.type_ref));
                    overlay.apply_doc(&mut t.doc);
                    state_features(&mut t.doc, &overlay.features);
                }
                (Member::Setter(t), Key::Property(n)) if t.js_name == *n => {
                    mismatched.extend(overlay.apply_return(&mut t.type_ref));
                }
                (Member::StaticGetter(t), Key::StaticProperty(n)) if t.js_name == *n => {
                    hit = true;
                    overlay.apply_retype(&mut t.type_ref);
                    mismatched.extend(overlay.apply_return(&mut t.type_ref));
                    overlay.apply_doc(&mut t.doc);
                    state_features(&mut t.doc, &overlay.features);
                }
                (Member::StaticSetter(t), Key::StaticProperty(n)) if t.js_name == *n => {
                    mismatched.extend(overlay.apply_return(&mut t.type_ref));
                }
                (Member::Method(t), Key::Method(n)) if t.js_name == *n => {
                    hit = true;
                    overlay.apply_retype(&mut t.return_type);
                    on_return(overlay.apply_return(&mut t.return_type));
                    overlay.apply_params(&mut t.params, &mut found, &mut mismatched);
                    overlay.apply_throws(&mut t.throws);
                    overlay.apply_doc(&mut t.doc);
                    state_features(&mut t.doc, &overlay.features);
                }
                (Member::StaticMethod(t), Key::StaticMethod(n)) if t.js_name == *n => {
                    hit = true;
                    overlay.apply_retype(&mut t.return_type);
                    on_return(overlay.apply_return(&mut t.return_type));
                    overlay.apply_params(&mut t.params, &mut found, &mut mismatched);
                    overlay.apply_throws(&mut t.throws);
                    overlay.apply_doc(&mut t.doc);
                    state_features(&mut t.doc, &overlay.features);
                }
                (Member::Constructor(t), Key::Constructor) => {
                    hit = true;
                    overlay.apply_params(&mut t.params, &mut found, &mut mismatched);
                    overlay.apply_throws(&mut t.throws);
                    overlay.apply_doc(&mut t.doc);
                    state_features(&mut t.doc, &overlay.features);
                }
                _ => {}
            }
        }
        if !hit {
            errors.push(format!("`{name}` has no {}", key.describe()));
        }
        for p in overlay.missing_params(&found) {
            errors.push(format!(
                "`{name}` {} has no parameter `{p}`",
                key.describe()
            ));
        }
        if overlay.own.is_some() && !returns_ok {
            mismatched.extend(return_mismatches);
        }
        mismatched.dedup();
        for m in mismatched {
            errors.push(format!("`{name}` {}: {m}", key.describe()));
        }
        if !seen.contains(&key) {
            seen.push(key);
        }
    }
}

/// The rendered `## Errors` section of a side doc, up to the next
/// section; `None` without one.
fn errors_section(doc: Option<&str>) -> Option<&str> {
    let doc = doc?;
    let start = if doc.starts_with("## Errors") {
        0
    } else {
        doc.find("\n## Errors")? + 1
    };
    let rest = &doc[start..];
    let end = rest.find("\n## ").unwrap_or(rest.len());
    Some(rest[..end].trim_end())
}

fn mismatch(scalar: AbiScalar, what: &str, ty: &TypeRef) -> String {
    format!(
        "{what} `{}` cannot cross as `@tw-abi {}` ({})",
        ty.format_ts(),
        scalar.as_str(),
        crate::parse::members::abi_rule(ty)
    )
}

/// The `@tw-abi` scalar an annotated type carries, if any.
fn scalar_leaf(ty: &TypeRef) -> Option<AbiScalar> {
    match ty {
        TypeRef::AbiScalar(s) => Some(*s),
        TypeRef::NumberLiteral(_, width) => width.0.first().map(|s| s.scalar),
        TypeRef::Array(inner) => scalar_leaf(inner),
        TypeRef::Union(u) => u.members().iter().find_map(scalar_leaf),
        TypeRef::Reference { generic_args, .. } => generic_args.iter().find_map(scalar_leaf),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::apply;

    fn errors(input: &str, side: &str) -> Vec<String> {
        let (module, mut gctx) = crate::parse::parse_single_source(input, None).unwrap();
        let (annotations, agctx) = crate::parse::parse_single_source(side, None).unwrap();
        assert!(
            !agctx.diagnostics.has_errors(),
            "side file did not parse cleanly"
        );
        apply(&mut gctx, &module, &annotations, &agctx)
    }

    const INPUT: &str = "
        interface Response { readonly status: number; redirect(url: string, status?: number): Response; }
        declare function fetch(url: string): Promise<Response>;
    ";

    #[test]
    fn clean_side_file_applies() {
        let side = "interface Response { /** @tw-abi u16 */ readonly status: number; }";
        assert!(errors(INPUT, side).is_empty());
    }

    #[test]
    fn a_members_evaluated_type_is_no_declaration_of_the_side_file() {
        let input = "
            interface D { a: string; }
            declare class C { m(): NonNullable<'a' | 'b'>; n(): any; }
        ";
        for side in [
            "declare class C { /** @throws {never} */ m(): NonNullable<'a' | 'b'>; }",
            "declare class C { /** @throws {never} */ m(): Exclude<'a' | 'b' | null, null>; }",
            "interface D { a: string; } declare class C { /** @throws {never} */ n(): Partial<D>; }",
        ] {
            assert_eq!(errors(input, side), [""; 0], "{side}");
        }
    }

    /// The IR of `input` under the side file `side`.
    fn annotated(input: &str, side: &str) -> String {
        let (module, mut gctx) = crate::parse::parse_single_source(input, None).unwrap();
        let (annotations, agctx) = crate::parse::parse_single_source(side, None).unwrap();
        assert_eq!(apply(&mut gctx, &module, &annotations, &agctx), [""; 0]);
        ts_gen_abi::text::print(&crate::lower::lower(&module, &gctx).ir)
    }

    #[test]
    fn a_side_feature_is_stated_on_what_its_declaration_names() {
        let input = "
            /** @tw-feature http */
            interface Response { status: number; redirect(url: string): Response; }
            declare var Response: { new (): Response; error(): Response };
            /** Fetches. */
            declare function fetch(url: string): Promise<Response>;
            declare function fetch(url: string, init: string): Promise<Response>;
            type Method = \"GET\" | \"POST\";
            declare enum Level { Low = 1 }
            type Body = string | Response;
            declare function send(m: Method, body: Body): void;
            declare const version: string;
            declare namespace Cache { function open(): void; }
            declare module \"m\" { export function h(): void; }
        ";
        let side = "
            /** @tw-feature fetch */
            interface Response {
              /** @tw-feature status */
              status: number;
              /** @tw-feature redirect */
              redirect(url: string): Response;
            }
            declare var Response: {
              /** @tw-feature make */
              new (): Response;
              /** @tw-feature make */
              error(): Response;
            };
            /** @tw-feature fetch */
            declare function fetch(url: string): Promise<Response>;
            /** @tw-feature http */
            interface Method {}
            /** @tw-feature levels */
            interface Level {}
            /** @tw-feature http */
            type Body = unknown;
            /** @tw-feature meta */
            declare const version: string;
            /** @tw-feature cache */
            declare namespace Cache {}
            /** @tw-feature mod */
            declare module \"m\" {}
        ";
        let out = annotated(input, side);
        for stated in [
            // The input's own tag, then the side file's.
            "@feature(\"http\", \"fetch\")\nclass Response {",
            "  @feature(\"make\")\n  new() throws;\n  @feature(\"make\")\n  static error(): Response throws;",
            "  @feature(\"status\")\n  get status(): f64;\n  @feature(\"status\")\n  set status(value: f64);",
            "  @feature(\"redirect\")\n  redirect(url: str): Response throws;",
            "/// Fetches.\n@feature(\"fetch\")\nfetch(url: str): future<Response>;",
            "@feature(\"fetch\")\nfetch(url: str, init: str): future<Response>;",
            "@feature(\"http\")\nenum Method {",
            "@feature(\"levels\")\nenum Level: i32 {",
            "@feature(\"http\")\nenum Body {",
            "@feature(\"meta\")\nget version(): str;",
            "@feature(\"cache\")\nnamespace Cache {",
            "@feature(\"mod\")\nmodule \"m\" {",
        ] {
            assert!(out.contains(stated), "no\n{stated}\nin\n{out}");
        }
    }

    #[test]
    fn a_side_feature_names_a_declaration_of_the_input() {
        for (side, want) in [
            (
                "/** @tw-feature a */ interface Nope {}",
                "no declaration named `Nope`",
            ),
            (
                "/** @tw-feature a */ declare const Response: any;",
                "no declaration named `Response`",
            ),
            (
                "/** @tw-feature a */ declare namespace fetch {}",
                "no declaration named `fetch`",
            ),
            (
                "/** @tw-feature a */ declare module \"m\" {}",
                "no `declare module \"m\"` block",
            ),
            (
                "interface Response { /** @tw-feature a */ code: number; }",
                "`Response` has no property `code`",
            ),
            (
                "/** @tw-feature a */ declare namespace NS { interface Inner {} }",
                "no declaration named `NS`",
            ),
        ] {
            assert_eq!(errors(INPUT, side), [want], "{side}");
        }
        // What a namespace declares isn't matched, tagged or not.
        let input = "declare namespace Cache { function open(): void; }";
        let side = "/** @tw-feature a */ declare namespace Cache { function open(): void; }";
        let errs = errors(input, side);
        assert!(
            errs.len() == 1 && errs[0].starts_with("`Cache`: only classes"),
            "{errs:?}"
        );
        // A side file states no deprecation.
        let side = "/** @deprecated */ interface Response { /** @deprecated */ status: number; }";
        let out = annotated(INPUT, side);
        assert!(!out.contains("deprecated"), "{out}");
    }

    #[test]
    fn a_symbol_keyed_side_member_is_out_of_reach() {
        let input = "interface List { [Symbol.iterator](): Iterator<string>; size(): number; }";
        let side = "interface List { /** @throws {never} */ [Symbol.iterator](): unknown; }";
        assert_eq!(
            errors(input, side),
            ["`List.[Symbol.iterator]`: a member keyed by a symbol cannot be annotated"]
        );
        let untagged = "interface List { [Symbol.iterator](): unknown; /** @throws {never} */ size(): number; }";
        assert_eq!(errors(input, untagged), [""; 0]);
    }

    #[test]
    fn missing_declaration() {
        let side = "interface Nope { /** @tw-abi u16 */ readonly status: number; }";
        assert_eq!(errors(INPUT, side), ["no declaration named `Nope`"]);
    }

    #[test]
    fn missing_alias() {
        let input = "
            interface Incoming { readonly colo: string; }
            interface Request<Cf = unknown> { readonly cf?: Cf; }
            type RequestInfo<Cf = unknown> = Request<Cf> | string;
        ";
        let side = "type RequestInfoo<Cf = Incoming> = Request<Cf> | string;";
        assert_eq!(errors(input, side), ["no declaration named `RequestInfoo`"]);
        let ambiguous = "
            declare module \"m\" { type RequestInfo<Cf = unknown> = Cf | string; }
            declare module \"n\" { type RequestInfo<Cf = unknown> = Cf | string; }
        ";
        let side = "type RequestInfo<Cf = Incoming> = Cf | string;";
        let errs = errors(ambiguous, side);
        assert_eq!(errs.len(), 1);
        assert!(errs[0].contains("names 2 declarations"), "{errs:?}");
    }

    #[test]
    fn errors_section_only() {
        use super::errors_section;
        assert_eq!(errors_section(Some("Creates a clone.")), None);
        assert_eq!(errors_section(None), None);
        let doc =
            "Creates a clone.\n\n## Errors\n\n* `TypeError` — used\n\n## Example\n\n```js\nx\n```";
        assert_eq!(
            errors_section(Some(doc)),
            Some("## Errors\n\n* `TypeError` — used")
        );
        let doc = "## Errors\n\n* `TypeError` — used";
        assert_eq!(errors_section(Some(doc)), Some(doc));
    }

    #[test]
    fn missing_member() {
        let side = "interface Response { /** @tw-abi u16 */ readonly code: number; }";
        assert_eq!(errors(INPUT, side), ["`Response` has no property `code`"]);
    }

    #[test]
    fn missing_parameter() {
        let side = "interface Response { /** @tw-abi code: u16 */ redirect(url: string, code?: number): Response; }";
        assert_eq!(
            errors(INPUT, side),
            ["`Response` method `redirect` has no parameter `code`"]
        );
    }

    #[test]
    fn scalar_mismatch() {
        // The side file types `url` as a number so its own tag is valid;
        // the input's `string` cannot carry it.
        let side =
            "/** @tw-abi url: u32 */ declare function fetch(url: number): Promise<Response>;";
        let errs = errors(INPUT, side);
        assert_eq!(errs.len(), 1);
        assert!(
            errs[0].contains("cannot cross as `@tw-abi u32`"),
            "{errs:?}"
        );
    }

    #[test]
    fn a_literal_takes_the_scalar_that_holds_it() {
        let input = "
            interface Node { readonly ELEMENT_NODE: 1; }
            declare var Node: { prototype: Node; new (): Node; readonly ELEMENT_NODE: 1; };
            declare class Shape { static readonly BELOW: -1; static readonly HALF: 0.5; }
        ";
        for side in [
            "declare class Node { /** @tw-abi u16 */ static readonly ELEMENT_NODE: number; }",
            "declare class Node { /** @tw-abi u16 */ static readonly ELEMENT_NODE: 1; }",
            "declare class Shape { /** @tw-abi i8 */ static readonly BELOW: number; }",
            "declare class Shape { /** @tw-abi f32 */ static readonly HALF: number; }",
        ] {
            assert_eq!(errors(input, side), [""; 0], "{side}");
        }
        // A literal that holds the scalar takes it wherever it is, and
        // lowering rejects it where it is no constant: on the instance.
        let (module, mut gctx) = crate::parse::parse_single_source(input, None).unwrap();
        let side = "interface Node { /** @tw-abi u16 */ readonly ELEMENT_NODE: 1; }";
        let (annotations, agctx) = crate::parse::parse_single_source(side, None).unwrap();
        assert_eq!(apply(&mut gctx, &module, &annotations, &agctx), [""; 0]);
        let stray = crate::lower::lower(&module, &gctx).stray_tags;
        assert!(
            matches!(&stray[..], [tag] if tag.overlaid && tag.message.contains("`Node.ELEMENT_NODE`")),
            "{stray:?}"
        );
        for (side, error) in [
            (
                "declare class Shape { /** @tw-abi u16 */ static readonly BELOW: number; }",
                "`Shape` static property `BELOW`: type `-1` cannot cross as `@tw-abi u16` (a literal takes a scalar that holds its value exactly)",
            ),
            (
                "declare class Shape { /** @tw-abi u16 */ static readonly HALF: number; }",
                "`Shape` static property `HALF`: type `0.5` cannot cross as `@tw-abi u16` (a literal takes a scalar that holds its value exactly)",
            ),
        ] {
            assert_eq!(errors(input, side), [error], "{side}");
        }
    }

    #[test]
    fn unsupported_declaration_kind() {
        let side = "declare namespace NS { interface Inner { /** @tw-abi u16 */ a: number; } }";
        let errs = errors(INPUT, side);
        assert_eq!(errs.len(), 1);
        assert!(errs[0].starts_with("`NS`: only classes"), "{errs:?}");
    }

    #[test]
    fn type_param_default_replaces_input() {
        let input = "
            interface Incoming { readonly colo: string; }
            interface Outgoing { readonly cacheTtl: number; }
            type Cf = Incoming | Outgoing;
            interface Request<Meta = unknown, Props = Cf> { readonly cf?: Props; }
        ";
        let side = "interface Request<Meta = unknown, Props = Incoming> {}";
        let (module, mut gctx) = crate::parse::parse_single_source(input, None).unwrap();
        let (annotations, agctx) = crate::parse::parse_single_source(side, None).unwrap();
        assert!(apply(&mut gctx, &module, &annotations, &agctx).is_empty());
        let id = module.types.iter().copied().find(|&id| {
            matches!(&gctx.get_type(id).kind, crate::ir::TypeKind::Interface(i) if i.name == "Request")
        }).unwrap();
        let crate::ir::TypeKind::Interface(req) = &gctx.get_type(id).kind else {
            unreachable!()
        };
        assert_eq!(
            req.type_params[1].default.as_ref().unwrap().format_ts(),
            "Incoming"
        );
        let bad = "interface Request<Nope = Incoming> {}";
        let (annotations, agctx) = crate::parse::parse_single_source(bad, None).unwrap();
        let errs = apply(&mut gctx, &module, &annotations, &agctx);
        assert_eq!(errs, ["`Request` has no type parameter `Nope`"]);
    }

    #[test]
    fn ambiguous_name() {
        let input = "
            declare module \"m\" { interface Thing { readonly a: number; } }
            declare module \"n\" { interface Thing { readonly a: number; } }
        ";
        let side = "interface Thing { /** @tw-abi u16 */ readonly a: number; }";
        let errs = errors(input, side);
        assert_eq!(errs.len(), 1);
        assert!(errs[0].contains("names 2 declarations"), "{errs:?}");
    }

    /// workers-types declares `DurableObject` globally and in
    /// `cloudflare:workers`: a side declaration names the one TypeScript
    /// would merge it with.
    #[test]
    fn a_side_declaration_names_the_one_of_its_module() {
        let input = "
            interface Thing { readonly a: number; }
            declare module \"m\" { interface Thing { readonly a: number; } }
            declare module \"n\" { interface Other { readonly a: number; } }
        ";
        let side = "
            /** @tw-feature top */
            interface Thing { /** @tw-abi u16 */ readonly a: number; }
            declare module \"m\" {
                /** @tw-feature inner */
                interface Thing { /** @tw-abi u8 */ readonly a: number; }
            }
            interface Other { /** @tw-abi i32 */ readonly a: number; }
        ";
        let out = annotated(input, side);
        let global = out.split("module \"m\"").next().unwrap();
        assert!(
            global.contains("@feature(\"top\")\ninterface Thing"),
            "{out}"
        );
        assert!(global.contains("get a(): u16;"), "{out}");
        let m = out.split("module \"m\"").nth(1).unwrap();
        let m = m.split("module \"n\"").next().unwrap();
        assert!(m.contains("@feature(\"inner\")"), "{out}");
        assert!(m.contains("get a(): u8;"), "{out}");
        // A name its own module doesn't declare is the one declaration of it.
        assert!(out.contains("get a(): i32;"), "{out}");
    }
}
