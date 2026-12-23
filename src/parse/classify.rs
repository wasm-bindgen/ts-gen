//! Interface classification: determine if an interface is class-like or a dictionary.

use std::collections::HashSet;

use crate::context::{GlobalContext, TypeId};
use crate::ir::*;
use crate::parse::members::member_type_refs;

/// Make each interface that declares one call signature and nothing else
/// the alias of a function type that signature writes: `interface F { (x:
/// T): R }` is `type F = (x: T) => R`. Runs once every declaration of an
/// interface has merged, so that says what the whole of it declares. A
/// call signature beside anything else, a parent or a second one
/// included, is skipped, and so is one an interface inherits: a function
/// type is no parent.
pub(crate) fn function_interfaces(gctx: &mut GlobalContext, roots: &[TypeId]) {
    // Phase 1 placeholders are in the arena but in no list.
    let listed: HashSet<TypeId> = roots.iter().copied().chain(gctx.listed_types()).collect();
    let ids: Vec<TypeId> = gctx
        .iter_types()
        .map(|(id, _)| id)
        .filter(|id| listed.contains(id))
        .collect();
    let alone: HashSet<TypeId> = ids
        .iter()
        .copied()
        .filter(|&id| lone_call(gctx, id).is_some())
        .collect();
    // A Rust type alias can't name itself, so an interface that would
    // stays one.
    let functions: HashSet<TypeId> = alone
        .iter()
        .copied()
        .filter(|&id| !reaches_itself(gctx, id, &alone))
        .collect();
    for &id in &ids {
        let decl = gctx.get_type_mut(id);
        let TypeKind::Interface(iface) = &mut decl.kind else {
            continue;
        };
        if functions.contains(&id) {
            let call = iface.call.remove(0);
            let alias = TypeAliasDecl {
                name: iface.name.clone(),
                type_params: std::mem::take(&mut iface.type_params),
                target: TypeRef::Function(call.sig),
                from_module: None,
                body_scope: iface.body_scope,
            };
            decl.kind = TypeKind::TypeAlias(alias);
            decl.doc = decl.doc.take().or(call.doc);
            continue;
        }
        if !iface.call.is_empty() {
            iface.classification = InterfaceClassification::ClassLike;
        }
    }
    for id in ids {
        let (name, parents): (String, Vec<Heritage>) = match &gctx.get_type(id).kind {
            TypeKind::Interface(i) => (i.name.clone(), i.extends.clone()),
            TypeKind::Class(c) => (c.name.clone(), c.extends.clone()),
            _ => continue,
        };
        let inherited: Vec<Option<FunctionSig>> = parents
            .iter()
            .map(|parent| inherited_function_sig(gctx, parent))
            .collect();
        if !inherited.iter().any(Option::is_some) {
            continue;
        }
        match &mut gctx.get_type_mut(id).kind {
            TypeKind::Interface(i) => {
                let mut iter = inherited.into_iter();
                i.extends.retain(|_| {
                    if let Some(sig) = iter.next().unwrap() {
                        if !i.call.iter().any(|c| c.sig.is_identical(&sig)) {
                            i.call.push(CallSignature { sig, doc: None });
                        }
                        false
                    } else {
                        true
                    }
                });
                if !i.call.is_empty() {
                    i.classification = InterfaceClassification::ClassLike;
                }
            }
            TypeKind::Class(c) => {
                let mut iter = inherited.into_iter();
                c.extends.retain(|_| iter.next().unwrap().is_none());
                crate::parse::members::skip_call_signature(&name, &mut gctx.diagnostics);
            }
            _ => unreachable!(),
        }
    }
}

/// The call signature of an interface that declares it and nothing else.
fn lone_call(gctx: &GlobalContext, id: TypeId) -> Option<&FunctionSig> {
    match &gctx.get_type(id).kind {
        TypeKind::Interface(i)
            if i.members.is_empty() && i.construct.is_empty() && i.extends.is_empty() =>
        {
            match &i.call[..] {
                [call] => Some(&call.sig),
                _ => None,
            }
        }
        _ => None,
    }
}

/// Whether the function type of `start` names `start`, itself or through
/// the aliases it names: those written, and the interfaces of `alone`.
/// A class or any other interface between is a type of its own, unless
/// an indexed access reads a member of it: that is the member's type, so
/// it reaches what the members do, and those of its parents.
fn reaches_itself(gctx: &GlobalContext, start: TypeId, alone: &HashSet<TypeId>) -> bool {
    use crate::parse::eval::{each_type, references};
    let mut seen = HashSet::new();
    let mut stack = vec![(start, false)];
    let mut found = false;
    while let Some((id, member)) = stack.pop() {
        let mut types: Vec<(&TypeRef, bool)> = Vec::new();
        let scope = match &gctx.get_type(id).kind {
            TypeKind::Interface(i) if alone.contains(&id) => {
                let sig = &i.call[0].sig;
                types.extend(sig.params.iter().map(|p| (&p.type_ref, false)));
                types.push((&sig.return_type, false));
                i.body_scope
            }
            TypeKind::TypeAlias(a) => {
                types.push((&a.target, member));
                a.body_scope
            }
            TypeKind::Interface(i) if member => {
                types.extend(i.extends.iter().map(|h| (&h.type_ref, true)));
                let members = i.members.iter().flat_map(member_type_refs);
                types.extend(members.map(|ty| (ty, false)));
                i.body_scope
            }
            TypeKind::Class(c) if member => {
                types.extend(c.extends.iter().map(|h| (&h.type_ref, true)));
                let members = c.members.iter().flat_map(member_type_refs);
                types.extend(members.map(|ty| (ty, false)));
                c.body_scope
            }
            _ => continue,
        };
        let mut reach = |ty: &TypeRef, member: bool| {
            references(
                ty,
                &mut |segments, _| match gctx.resolve_path(scope, &segments.join(".")) {
                    Some(named) if named == start => found = true,
                    Some(named) if seen.insert((named, member)) => stack.push((named, member)),
                    _ => {}
                },
            );
        };
        for (ty, member) in types {
            reach(ty, member);
            each_type(ty, &mut |ty| {
                if let TypeRef::IndexedAccess(object, _) = ty {
                    reach(object, true);
                }
            });
        }
    }
    found
}

/// The function signature `parent` names, through any aliases of it.
fn inherited_function_sig(gctx: &GlobalContext, parent: &Heritage) -> Option<FunctionSig> {
    let mut seen = HashSet::new();
    let (mut ty, mut scope) = (&parent.type_ref, parent.scope);
    loop {
        let TypeRef::Reference { segments, .. } = ty else {
            return match ty {
                TypeRef::Function(sig) => Some(sig.clone()),
                _ => None,
            };
        };
        let id = gctx.resolve_path(scope, &segments.join("."))?;
        let TypeKind::TypeAlias(alias) = &gctx.get_type(id).kind else {
            return None;
        };
        if !seen.insert(id) {
            return None;
        }
        (ty, scope) = (&alias.target, alias.body_scope);
    }
}

/// Classify an interface based on its members.
///
/// - **Dictionary**: Only has properties (getters/setters), no methods — gets
///   builder pattern and property accessors. Includes interfaces with required
///   properties (the builder validates them at runtime).
/// - **ClassLike**: Has methods, constructors, or static members
/// - **Unclassified**: Empty or unclear
pub fn classify_interface(members: &[Member]) -> InterfaceClassification {
    if members.is_empty() {
        return InterfaceClassification::Unclassified;
    }

    let mut has_methods = false;
    let mut has_properties = false;

    for member in members {
        match member {
            Member::Method(_) | Member::StaticMethod(_) => {
                has_methods = true;
            }
            Member::Constructor(_) => {
                has_methods = true;
            }
            Member::Getter(_) | Member::Setter(_) => {
                has_properties = true;
            }
            Member::StaticGetter(_) | Member::StaticSetter(_) => {
                has_methods = true;
            }
            Member::IndexSignature(_) => {}
        }
    }

    if has_methods {
        InterfaceClassification::ClassLike
    } else if has_properties {
        InterfaceClassification::Dictionary
    } else {
        InterfaceClassification::Unclassified
    }
}

/// Makes optional the required dictionary fields a parameter fixes to one
/// string literal through a type argument (`options: GetOptions<"text">`
/// over `interface GetOptions<Type> { type: Type }`): the call fills the
/// field, so a caller builds the dictionary without it. A type parameter
/// bounded by literals has its enums instead.
pub(crate) fn literal_fields_optional(gctx: &mut GlobalContext) {
    let mut fixed: HashSet<(TypeId, usize)> = HashSet::new();
    let mut params = |gctx: &GlobalContext, params: &[Param], scope| {
        for p in params {
            let ty = p
                .type_ref
                .split_empties()
                .map_or_else(|| p.type_ref.clone(), |(t, _)| t);
            let TypeRef::Reference {
                segments,
                generic_args,
            } = &ty
            else {
                continue;
            };
            if !generic_args
                .iter()
                .any(|a| matches!(a, TypeRef::StringLiteral(_)))
            {
                continue;
            }
            let Some(id) = gctx.resolve_path(scope, &segments.join(".")) else {
                continue;
            };
            for (index, a) in generic_args.iter().enumerate() {
                if matches!(a, TypeRef::StringLiteral(_)) {
                    fixed.insert((id, index));
                }
            }
        }
    };
    for (_, decl) in gctx.iter_types() {
        let (members, construct): (&[Member], &[ConstructorMember]) = match &decl.kind {
            TypeKind::Class(c) => (&c.members, &[]),
            TypeKind::Interface(i) => (&i.members, &i.construct),
            TypeKind::Function(f) => {
                params(gctx, &f.params, f.body_scope);
                for o in &f.overloads {
                    params(gctx, &o.params, o.body_scope);
                }
                continue;
            }
            _ => continue,
        };
        for m in members {
            match m {
                Member::Method(m) => params(gctx, &m.params, m.body_scope),
                Member::StaticMethod(m) => params(gctx, &m.params, m.body_scope),
                Member::Constructor(c) => params(gctx, &c.params, c.scope),
                _ => {}
            }
        }
        for c in construct {
            params(gctx, &c.params, c.scope);
        }
    }
    for (id, index) in fixed {
        let TypeKind::Interface(i) = &mut gctx.get_type_mut(id).kind else {
            continue;
        };
        if !matches!(i.classification, InterfaceClassification::Dictionary) {
            continue;
        }
        let Some(name) = i
            .type_params
            .get(index)
            .filter(|p| p.constraint.is_none())
            .map(|p| p.name.clone())
        else {
            continue;
        };
        let mut filled = Vec::new();
        for m in &mut i.members {
            if let Member::Getter(g) = m {
                if is_type_param(&g.type_ref, &name) && !g.optional {
                    g.optional = true;
                    filled.push(g.js_name.clone());
                }
            }
        }
        gctx.literal_fills
            .extend(filled.into_iter().map(|field| (id, field)));
    }
}

/// Reads an interface's optional methods as optional properties of
/// function type (`element?(e: Element): void` as `element?: (e: Element)
/// => void`), which TypeScript takes one for the other. Only where the
/// interface is then properties alone, so it's an object a caller writes:
/// beside a required method the object is one to call through, and its
/// optional methods stay methods on it.
pub(crate) fn optional_methods_as_properties(gctx: &mut GlobalContext) {
    let ids: Vec<TypeId> = gctx
        .iter_types()
        .filter(|(id, decl)| {
            matches!(&decl.kind, TypeKind::Interface(i)
                if i.members.iter().any(|m| matches!(m, Member::Method(_))))
                && properties_alone(gctx, *id, &mut HashSet::new())
        })
        .map(|(id, _)| id)
        .collect();
    for id in ids {
        let TypeKind::Interface(iface) = &gctx.get_type(id).kind else {
            continue;
        };
        let mut members = Vec::new();
        for m in &iface.members {
            let Member::Method(m) = m else {
                members.push(m.clone());
                continue;
            };
            // The method's own scope binds nothing, so its types resolve
            // in the body it's written in.
            let scope = gctx.scopes.get(m.body_scope).parent.unwrap_or(m.body_scope);
            let type_ref = TypeRef::Function(FunctionSig {
                params: m.params.clone(),
                return_type: Box::new(m.return_type.clone()),
            });
            members.push(Member::Getter(GetterMember {
                scope,
                js_name: m.js_name.clone(),
                type_ref: type_ref.clone(),
                optional: true,
                doc: m.doc.clone(),
                throws: Throws::None,
            }));
            members.push(Member::Setter(SetterMember {
                scope,
                js_name: m.js_name.clone(),
                type_ref,
                doc: m.doc.clone(),
                slice_mode: None,
            }));
        }
        if let TypeKind::Interface(iface) = &mut gctx.get_type_mut(id).kind {
            iface.classification = classify_interface(&members);
            iface.members = members;
        }
    }
}

/// Whether an interface is properties alone once its optional methods read
/// as properties: no required, generic or overloaded method, nothing
/// static or constructed, and no parent with one.
fn properties_alone(gctx: &GlobalContext, id: TypeId, seen: &mut HashSet<TypeId>) -> bool {
    if !seen.insert(id) {
        return true;
    }
    let iface = match &gctx.get_type(id).kind {
        TypeKind::Interface(i) => i,
        TypeKind::Class(_) => return false,
        _ => return true,
    };
    let mut names = HashSet::new();
    let own = iface.construct.is_empty()
        && iface.members.iter().all(|m| match m {
            Member::Getter(g) => names.insert(&g.js_name),
            Member::Setter(_) | Member::IndexSignature(_) => true,
            Member::Method(m) => m.optional && m.type_params.is_empty() && names.insert(&m.js_name),
            _ => false,
        });
    own && iface.extends.iter().all(|h| match &h.type_ref {
        TypeRef::Reference { segments, .. } => gctx
            .resolve_path(h.scope, &segments.join("."))
            .is_none_or(|parent| properties_alone(gctx, parent, seen)),
        _ => true,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn getter(name: &str, optional: bool) -> Member {
        Member::Getter(GetterMember {
            scope: crate::parse::scope::ScopeId::DUMMY,
            js_name: name.to_string(),
            type_ref: TypeRef::Any,
            optional,
            doc: None,
            throws: crate::ir::Throws::None,
        })
    }

    fn static_getter(name: &str) -> Member {
        Member::StaticGetter(StaticGetterMember {
            scope: crate::parse::scope::ScopeId::DUMMY,
            js_name: name.to_string(),
            type_ref: TypeRef::Any,
            optional: false,
            doc: None,
            throws: crate::ir::Throws::None,
        })
    }

    fn method(name: &str) -> Member {
        Member::Method(MethodMember {
            name: name.to_string(),
            js_name: name.to_string(),
            type_params: vec![],
            params: vec![],
            return_type: TypeRef::Void,
            optional: false,
            doc: None,
            throws: crate::ir::Throws::None,
            body_scope: crate::parse::scope::ScopeId::DUMMY,
        })
    }

    #[test]
    fn empty_is_unclassified() {
        assert_eq!(
            classify_interface(&[]),
            InterfaceClassification::Unclassified
        );
    }

    #[test]
    fn all_optional_getters_is_dictionary() {
        let members = vec![getter("foo", true), getter("bar", true)];
        assert_eq!(
            classify_interface(&members),
            InterfaceClassification::Dictionary
        );
    }

    #[test]
    fn required_getter_is_dictionary() {
        // Properties-only interfaces are dictionaries regardless of optionality.
        // The builder validates required properties at runtime.
        let members = vec![getter("foo", false)];
        assert_eq!(
            classify_interface(&members),
            InterfaceClassification::Dictionary
        );
    }

    #[test]
    fn methods_is_class_like() {
        let members = vec![method("do_thing")];
        assert_eq!(
            classify_interface(&members),
            InterfaceClassification::ClassLike
        );
    }

    #[test]
    fn static_getter_is_class_like() {
        let members = vec![static_getter("instance")];
        assert_eq!(
            classify_interface(&members),
            InterfaceClassification::ClassLike
        );
    }

    #[test]
    fn optional_getters_with_static_is_class_like() {
        // Regression: static properties should prevent Dictionary classification
        let members = vec![getter("foo", true), static_getter("bar")];
        assert_eq!(
            classify_interface(&members),
            InterfaceClassification::ClassLike
        );
    }

    fn parsed(src: &str) -> (Module, GlobalContext) {
        crate::parse::parse_single_source(src, None).unwrap()
    }

    fn kind<'a>(module: &Module, gctx: &'a GlobalContext, name: &str) -> &'a TypeKind {
        let decls: Vec<_> = module
            .types
            .iter()
            .map(|&id| &gctx.get_type(id).kind)
            .filter(|kind| crate::parse::declaration_name(kind).as_deref() == Some(name))
            .collect();
        assert_eq!(decls.len(), 1, "one declaration of {name}: {decls:?}");
        decls[0]
    }

    /// The function type `name` is an alias of, with its type parameters.
    fn function_alias<'a>(
        module: &Module,
        gctx: &'a GlobalContext,
        name: &str,
    ) -> (Vec<&'a str>, &'a FunctionSig) {
        match kind(module, gctx, name) {
            TypeKind::TypeAlias(TypeAliasDecl {
                type_params,
                target: TypeRef::Function(sig),
                ..
            }) => (type_params.iter().map(|p| p.name.as_str()).collect(), sig),
            other => panic!("{name} is not an alias of a function type: {other:?}"),
        }
    }

    fn call_warnings(gctx: &GlobalContext) -> Vec<&str> {
        gctx.diagnostics
            .diagnostics
            .iter()
            .map(|d| d.message.as_str())
            .filter(|m| m.starts_with("Call signature"))
            .collect()
    }

    #[test]
    fn lone_call_signature_is_a_function_type() {
        let (module, gctx) = parsed(
            "interface FrameRequestCallback { (time: number): void; }
             type Written = (time: number) => void;",
        );
        let (params, sig) = function_alias(&module, &gctx, "FrameRequestCallback");
        assert!(params.is_empty());
        let (_, written) = function_alias(&module, &gctx, "Written");
        assert_eq!(sig, written);
        assert_eq!(sig.params.len(), 1);
        assert_eq!(sig.params[0].name, "time");
        assert_eq!(sig.params[0].type_ref, TypeRef::Number);
        assert_eq!(*sig.return_type, TypeRef::Void);
        assert!(call_warnings(&gctx).is_empty());
    }

    #[test]
    fn generic_call_signature_interface_is_a_generic_alias() {
        let (module, gctx) = parsed(
            "interface Sink<O> { push(chunk: O): void; }
             interface Transform<I, O> { (chunk: I, sink: Sink<O>): O | undefined; }",
        );
        let (params, sig) = function_alias(&module, &gctx, "Transform");
        assert_eq!(params, ["I", "O"]);
        assert_eq!(sig.params[0].type_ref, TypeRef::ident("I"));
        assert!(call_warnings(&gctx).is_empty());
    }

    #[test]
    fn call_signature_reads_as_the_function_type_it_writes() {
        // `this` is no argument, a result left off is `any`, and a rest
        // parameter is variadic.
        let (module, gctx) = parsed(
            "interface Listener { (this: Window, ev: Event): any; }
             interface Untyped { (value); }
             interface Rest { (first: string, ...rest: number[]): void; }
             interface Window {} interface Event {}",
        );
        let (_, listener) = function_alias(&module, &gctx, "Listener");
        assert_eq!(listener.params.len(), 1);
        assert_eq!(listener.params[0].name, "ev");
        let (_, untyped) = function_alias(&module, &gctx, "Untyped");
        assert_eq!(*untyped.return_type, TypeRef::Any);
        let (_, rest) = function_alias(&module, &gctx, "Rest");
        assert!(rest.params[1].variadic);
        assert!(call_warnings(&gctx).is_empty());
    }

    #[test]
    fn type_literal_of_one_call_signature_is_a_function_type() {
        let (module, gctx) = parsed(
            "type Done = { (count: number): void };
             type Written = (count: number) => void;
             declare function finish(done: { (count: number): void }): void;",
        );
        let (_, done) = function_alias(&module, &gctx, "Done");
        let (_, written) = function_alias(&module, &gctx, "Written");
        assert_eq!(done, written);
        let TypeKind::Function(finish) = kind(&module, &gctx, "finish") else {
            panic!("finish is a function");
        };
        assert_eq!(finish.params[0].type_ref, TypeRef::Function(done.clone()));
        assert!(call_warnings(&gctx).is_empty());
    }

    #[test]
    fn call_signature_literal_is_no_shape_to_hoist() {
        let (module, gctx) = parsed(
            "interface Event {}
             type Listener = { (e: Event): void } | { handleEvent(e: Event): void };
             type Tagged = { (e: Event): void } & { tag: string };
             type Written = (e: Event) => void;",
        );
        let (_, written) = function_alias(&module, &gctx, "Written");
        let function = TypeRef::Function(written.clone());
        let TypeKind::TypeAlias(listener) = kind(&module, &gctx, "Listener") else {
            panic!("Listener is an alias");
        };
        let TypeRef::Union(arms) = &listener.target else {
            panic!("Listener is a union: {:?}", listener.target);
        };
        assert_eq!(arms.members()[0], function);
        let TypeKind::TypeAlias(tagged) = kind(&module, &gctx, "Tagged") else {
            panic!("Tagged is an alias");
        };
        let TypeRef::Intersection(parts) = &tagged.target else {
            panic!("Tagged is an intersection: {:?}", tagged.target);
        };
        assert_eq!(parts[0], function);
        assert!(call_warnings(&gctx).is_empty());
    }

    #[test]
    fn call_signature_beside_anything_else_stays_on_interface() {
        let (module, gctx) = parsed(
            "interface Mixed { (x: number): void; label: string; }
             interface Overloaded { (x: number): void; (x: string): void; }
             interface Base { label: string; }
             interface Extending extends Base { (x: number): void; }
             interface Split { (x: number): void; }
             interface Split { label: string; }
             interface Twice { (x: number): void; }
             interface Twice { (x: string): void; }",
        );
        for (name, count) in [
            ("Mixed", 1),
            ("Overloaded", 2),
            ("Extending", 1),
            ("Split", 1),
            ("Twice", 2),
        ] {
            let iface = interface(&module, &gctx, name);
            assert_eq!(iface.call.len(), count, "{name}");
            assert_eq!(
                iface.classification,
                InterfaceClassification::ClassLike,
                "{name}"
            );
        }
        assert!(call_warnings(&gctx).is_empty());
    }

    fn skipped(names: &[&str]) -> Vec<String> {
        names
            .iter()
            .map(|name| format!("Call signature on `{name}` is not supported, skipping"))
            .collect()
    }

    fn interface<'a>(module: &Module, gctx: &'a GlobalContext, name: &str) -> &'a InterfaceDecl {
        match kind(module, gctx, name) {
            TypeKind::Interface(i) => i,
            other => panic!("{name} is not an interface: {other:?}"),
        }
    }

    // A Rust type alias can't name itself, so the interface stays one with its call signature.
    #[test]
    fn call_signature_that_reaches_its_interface_stays_interface() {
        let (module, gctx) = parsed(
            "interface Visitor { (node: string, children: Visitor[]): void; }
             interface Chain { (sel: string): Chain; }
             interface Ping { (pong: Pong): void; }
             interface Pong { (ping: Ping): void; }
             type Nodes = Through[];
             interface Through { (nodes: Nodes): void; }
             interface Holder { plain: Plain; }
             interface Plain { (holder: Holder): void; }",
        );
        let recursive = ["Visitor", "Chain", "Ping", "Pong", "Through"];
        for name in recursive {
            let iface = interface(&module, &gctx, name);
            assert_eq!(iface.call.len(), 1, "{name}");
            assert_eq!(
                iface.classification,
                InterfaceClassification::ClassLike,
                "{name}"
            );
        }
        // An interface between is a type of its own, which ends the cycle.
        function_alias(&module, &gctx, "Plain");
        assert!(call_warnings(&gctx).is_empty());
    }

    // An indexed access is the type of a member, so it reaches what the
    // members of its object do.
    #[test]
    fn call_signature_that_reaches_its_interface_by_a_member_stays_interface() {
        let (module, gctx) = parsed(
            "interface Ctx { next: Handler; }
             interface Handler { (ctx: Ctx, next: Ctx['next']): void; }
             interface Options { done?: Done; }
             interface Done { (done: NonNullable<Options['done']>): void; }
             declare class Emitter { listener: Listener; }
             interface Listener { (listener: Emitter['listener']): void; }
             interface Base { up: Up; }
             interface Derived extends Base {}
             interface Up { (up: Derived['up']): void; }
             interface Other { other: string; }
             interface Free { (ctx: Ctx, other: Other['other']): void; }",
        );
        let recursive = ["Handler", "Done", "Listener", "Up"];
        for name in recursive {
            let iface = interface(&module, &gctx, name);
            assert_eq!(iface.call.len(), 1, "{name}");
            assert_eq!(
                iface.classification,
                InterfaceClassification::ClassLike,
                "{name}"
            );
        }
        function_alias(&module, &gctx, "Free");
        assert!(call_warnings(&gctx).is_empty());
    }

    // Nothing binds the parameters a call signature declares.
    #[test]
    fn generic_call_signature_is_skipped() {
        let (module, gctx) = parsed(
            "interface Id { <T>(x: T): T; }
             type Lit = { <T>(x: T): T };",
        );
        for name in ["Id", "Lit"] {
            assert!(interface(&module, &gctx, name).members.is_empty());
        }
        assert_eq!(call_warnings(&gctx), skipped(&["Id", "Lit"]));
    }

    // What extends a function type copies its call signature onto the
    // interface and drops the function-type parent.
    #[test]
    fn inherited_call_signature_moves_onto_interface() {
        let (module, gctx) = parsed(
            "interface Ev {}
             interface F { (e: Ev): void; }
             type Written = (e: Ev) => void;
             type Renamed = Written;
             interface Ext extends F { tag: string; }
             interface ExtOnly extends F {}
             interface ExtWritten extends Renamed { tag: string; }
             type Tagged = F & { tag: string };
             interface Base { tag: string; }
             interface Kept extends Base, F {}",
        );
        let parents = |name: &str| -> Vec<String> {
            interface(&module, &gctx, name)
                .extends
                .iter()
                .map(|h| h.type_ref.format_ts())
                .collect()
        };
        for name in ["Ext", "ExtOnly", "ExtWritten", "Tagged"] {
            assert!(parents(name).is_empty(), "{name}");
            let iface = interface(&module, &gctx, name);
            assert_eq!(iface.call.len(), 1, "{name}");
            assert_eq!(
                iface.classification,
                InterfaceClassification::ClassLike,
                "{name}"
            );
        }
        assert_eq!(parents("Kept"), ["Base"]);
        assert_eq!(interface(&module, &gctx, "Kept").call.len(), 1);
        assert!(call_warnings(&gctx).is_empty());
    }

    // TypeScript reads identical signatures as one, whatever a parameter
    // is named.
    #[test]
    fn identical_call_signatures_are_one() {
        let (module, gctx) = parsed(
            "interface VoidFunction { (): void; }
             interface VoidFunction { (): void; }
             interface Named { (x: number): void; }
             interface Named { (y: number): void; }",
        );
        function_alias(&module, &gctx, "VoidFunction");
        let (_, named) = function_alias(&module, &gctx, "Named");
        assert_eq!(named.params[0].name, "x");
        assert!(call_warnings(&gctx).is_empty());
    }

    #[test]
    fn call_signature_doc_is_the_alias_doc() {
        let (module, gctx) = parsed(
            "interface Documented {
               /** Called once a frame. */
               (time: number): void;
             }
             /** The interface's own. */
             interface Both {
               /** The signature's. */
               (time: number): void;
             }
             interface Throwing {
               /** @throws {TypeError} when it must. */
               (time: number): void;
             }",
        );
        let doc = |name: &str| {
            module
                .types
                .iter()
                .map(|&id| gctx.get_type(id))
                .find(|d| crate::parse::declaration_name(&d.kind).as_deref() == Some(name))
                .and_then(|d| d.doc.clone())
        };
        function_alias(&module, &gctx, "Documented");
        assert_eq!(doc("Documented").as_deref(), Some("Called once a frame."));
        assert_eq!(doc("Both").as_deref(), Some("The interface's own."));
        function_alias(&module, &gctx, "Throwing");
        let throws: Vec<_> = gctx
            .diagnostics
            .diagnostics
            .iter()
            .map(|d| d.message.as_str())
            .filter(|m| m.contains("@throws"))
            .collect();
        assert_eq!(
            throws,
            ["`@throws` on the call signature of `Throwing` is not supported, skipping"]
        );
    }

    #[test]
    fn call_signature_of_a_class_instance_is_skipped() {
        let (module, gctx) = parsed(
            "interface Codec { (input: string): string; }
             declare var Codec: { new (): Codec; prototype: Codec; };
             declare class Shape {}
             interface Shape { (x: number): void; }",
        );
        for name in ["Codec", "Shape"] {
            assert!(
                matches!(kind(&module, &gctx, name), TypeKind::Class(_)),
                "{name}"
            );
        }
        assert_eq!(
            call_warnings(&gctx),
            [
                "Call signature on `Codec` is not supported, skipping",
                "Call signature on `Shape` is not supported, skipping",
            ]
        );
    }

    #[test]
    fn call_signature_interfaces_merge_across_files() {
        let dir = std::env::temp_dir().join(format!("ts-gen-callbacks-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (a, b) = (dir.join("a.d.ts"), dir.join("b.d.ts"));
        std::fs::write(
            &a,
            "interface Lone { (x: number): void; }
             interface Grown { (x: number): void; }
             interface Same { (): void; }",
        )
        .unwrap();
        std::fs::write(
            &b,
            "interface Grown { label: string; } interface Same { (): void; }",
        )
        .unwrap();
        let result = crate::parse::parse_dts_files(&[&a, &b], None);
        std::fs::remove_dir_all(&dir).unwrap();
        let (module, gctx) = result.unwrap();
        function_alias(&module, &gctx, "Lone");
        function_alias(&module, &gctx, "Same");
        let grown = interface(&module, &gctx, "Grown");
        assert_eq!(grown.call.len(), 1);
        assert_eq!(grown.classification, InterfaceClassification::ClassLike);
        assert!(call_warnings(&gctx).is_empty());
    }
}
