//! Convert oxc TypeScript type AST nodes to our IR `TypeRef`.
//!
//! Type conversion is purely syntactic: it walks the AST and produces
//! a `TypeRef`. Name resolution — figuring out whether `T` refers to a
//! declared type or to an in-scope generic parameter — is deferred to
//! codegen, which consults the scope chain at the relevant use site.
//!
//! However, the converter still needs to understand *some* lexical
//! scope, for one reason: function type literals (`(x: T) => U`)
//! introduce their own type-parameter scope. Each such literal
//! allocates a fresh child scope on the arena so its `T` shadows any
//! outer `T` for the duration of the conversion. Child scopes are
//! appended to the arena and their IDs stay stable.

use oxc_ast::ast::*;

use crate::ir::{TypeRef, Width};
use crate::parse::ctx::ParseCtx;
use crate::parse::docs::DocComments;
use crate::parse::scope::{Binding, ScopeArena, ScopeId};
use crate::util::diagnostics::DiagnosticCollector;
use crate::util::naming::to_snake_case;

/// Convert an oxc `TSType` to our IR `TypeRef` with no enclosing
/// type-parameter scope. Use [`convert_ts_type_scoped`] when the
/// surrounding context (a class body, method, type alias, ...)
/// introduces type parameters that should be visible to nested types.
///
/// Internally allocates a throwaway scope arena. Suitable for sites
/// that genuinely have no surrounding scope (top-level type-param
/// declarations' constraints / defaults, isolated helpers in tests).
/// Production parse paths should prefer [`convert_ts_type_scoped`]
/// with a real `ParseCtx`.
pub fn convert_ts_type(ts_type: &TSType<'_>, diag: &mut DiagnosticCollector) -> TypeRef {
    let mut scratch = ScopeArena::new();
    let root = scratch.create_root();
    convert_ts_type_with_arena(ts_type, root, &mut scratch, diag, None)
}

/// Convert an oxc `TSType` to our IR `TypeRef`, with a lexical scope
/// rooted at `scope`.
///
/// Every named reference becomes a [`TypeRef::Reference`]; codegen
/// disambiguates declared types from in-scope generic parameters via
/// `scopes.resolve_binding`. The scope is consulted only to manage
/// nested function-type literals that declare their own type
/// parameters — those allocate child scopes so the inner parameter
/// shadows any outer one (TypeScript's standard rules).
pub fn convert_ts_type_scoped(
    ts_type: &TSType<'_>,
    scope: ScopeId,
    ctx: &mut ParseCtx<'_, '_>,
) -> TypeRef {
    convert_ts_type_with_arena(ts_type, scope, ctx.scopes, ctx.diag, Some(ctx.docs))
}

/// Internal: walk a `TSType` against a raw scope-arena handle.
///
/// Public converters route through this so they can be called either
/// with a full `ParseCtx` (production paths) or with a throwaway
/// arena (the bare `convert_ts_type` helper).
pub(crate) fn convert_ts_type_with_arena(
    ts_type: &TSType<'_>,
    scope: ScopeId,
    scopes: &mut ScopeArena,
    diag: &mut DiagnosticCollector,
    docs: Option<&DocComments<'_>>,
) -> TypeRef {
    let ts_type = ts_type.without_parenthesized();

    match ts_type {
        // === Keyword types ===
        TSType::TSAnyKeyword(_) => TypeRef::Any,
        TSType::TSBooleanKeyword(_) => TypeRef::Boolean,
        TSType::TSBigIntKeyword(_) => TypeRef::BigInt,
        TSType::TSNeverKeyword(_) => TypeRef::Never,
        TSType::TSNullKeyword(_) => TypeRef::Null,
        TSType::TSNumberKeyword(_) => TypeRef::Number,
        TSType::TSObjectKeyword(_) => TypeRef::Object,
        TSType::TSStringKeyword(_) => TypeRef::String,
        TSType::TSSymbolKeyword(_) => TypeRef::Symbol,
        TSType::TSUndefinedKeyword(_) => TypeRef::Undefined,
        TSType::TSUnknownKeyword(_) => TypeRef::Unknown,
        TSType::TSVoidKeyword(_) => TypeRef::Void,
        TSType::TSIntrinsicKeyword(_) => TypeRef::Any,

        // === Type reference (named type, generic instantiation) ===
        TSType::TSTypeReference(type_ref) => convert_type_reference(type_ref, scope, scopes, diag, docs),

        // === Array types ===
        TSType::TSArrayType(arr) => {
            let inner = convert_ts_type_with_arena(&arr.element_type, scope, scopes, diag, docs);
            TypeRef::Array(Box::new(inner))
        }

        // === Union types ===
        TSType::TSUnionType(union_type) => {
            let types: Vec<TypeRef> = union_type
                .types
                .iter()
                .map(|t| convert_ts_type_with_arena(t, scope, scopes, diag, docs))
                .collect();
            TypeRef::union(types)
        }

        // === Intersection types ===
        TSType::TSIntersectionType(inter) => {
            let types: Vec<TypeRef> = inter
                .types
                .iter()
                .map(|t| convert_ts_type_with_arena(t, scope, scopes, diag, docs))
                .collect();
            // An inline object type beside a primitive or a type parameter
            // only brands it (`T & { __brand: B }`).
            let branded = types.iter().any(|t| match t {
                TypeRef::Reference {
                    segments,
                    generic_args,
                } if segments.len() == 1 && generic_args.is_empty() => matches!(
                    scopes.resolve_binding(scope, &segments[0]),
                    Some(Binding::TypeParam | Binding::Erased(_))
                ),
                t => primitive(t),
            });
            if branded {
                warn_branded(&types, diag);
            }
            let types = types
                .into_iter()
                .map(|t| match t {
                    TypeRef::ObjectLiteral(_) if branded => TypeRef::Object,
                    t => t,
                })
                .collect();
            simplify_intersection(types)
        }

        // === Tuple types ===
        TSType::TSTupleType(tuple) => {
            let types: Vec<TypeRef> = tuple
                .element_types
                .iter()
                .map(|elem| convert_tuple_element(elem, scope, scopes, diag, docs))
                .collect();
            TypeRef::Tuple(types)
        }

        // === Function types ===
        TSType::TSFunctionType(func) => {
            let sig = convert_function_type(func, scope, scopes, diag, docs);
            TypeRef::Function(sig)
        }

        // === Literal types ===
        TSType::TSLiteralType(lit) => convert_literal_type(lit, diag),

        // === Type literal (object type) ===
        TSType::TSTypeLiteral(lit) => {
            inline_object(lit, scope, scopes, diag, docs).unwrap_or_else(|| {
                if !lit.members.is_empty() {
                    diag.warn(
                        "Inline object types other than properties alone or one index signature are not supported, reading as an untyped value",
                    );
                }
                TypeRef::Object
            })
        }

        // === Constructor type ===
        TSType::TSConstructorType(_) => {
            diag.warn("Constructor types are not supported, reading as an untyped value");
            TypeRef::Any
        }

        // === Conditional types, mapped types, template literals, etc. ===
        TSType::TSConditionalType(_) => {
            diag.warn("Conditional types are not supported, reading as an untyped value");
            TypeRef::Unresolved("conditional type".to_string())
        }
        TSType::TSMappedType(mapped) => {
            // An `as` clause remaps keys, which evaluation doesn't follow.
            if mapped.name_type.is_some() {
                diag.warn("Mapped types with an `as` clause are not supported, reading as an untyped value");
                return TypeRef::Unresolved("mapped type".to_string());
            }
            let modifier = |m: Option<TSMappedTypeModifierOperator>| match m {
                Some(TSMappedTypeModifierOperator::True | TSMappedTypeModifierOperator::Plus) => {
                    Some(crate::ir::Modifier::Add)
                }
                Some(TSMappedTypeModifierOperator::Minus) => Some(crate::ir::Modifier::Remove),
                None => None,
            };
            TypeRef::Mapped(Box::new(crate::ir::MappedType {
                key: mapped.key.name.to_string(),
                keys: convert_ts_type_with_arena(&mapped.constraint, scope, scopes, diag, docs),
                value: mapped
                    .type_annotation
                    .as_ref()
                    .map(|t| convert_ts_type_with_arena(t, scope, scopes, diag, docs)),
                optional: modifier(mapped.optional),
                readonly: modifier(mapped.readonly),
            }))
        }
        // Only evaluation reads a template, applying it to literals.
        TSType::TSTemplateLiteralType(t) if !t.types.is_empty() => {
            TypeRef::Template {
                quasis: t
                    .quasis
                    .iter()
                    .map(|q| q.value.cooked.as_ref().unwrap_or(&q.value.raw).to_string())
                    .collect(),
                types: t
                    .types
                    .iter()
                    .map(|t| convert_ts_type_with_arena(t, scope, scopes, diag, docs))
                    .collect(),
            }
        }
        TSType::TSTemplateLiteralType(_) => TypeRef::String,
        TSType::TSIndexedAccessType(access) => {
            let object = match &access.object_type {
                TSType::TSTypeLiteral(lit) => {
                    TypeRef::ObjectLiteral(object_props(lit, scope, scopes, diag, docs))
                }
                other => convert_ts_type_with_arena(other, scope, scopes, diag, docs),
            };
            // An erased parameter key stays a reference, so evaluation
            // reads it at its bound's keys (`M[K]`, `K extends keyof M`).
            let index = match &access.index_type {
                TSType::TSTypeReference(r)
                    if r.type_arguments.is_none()
                        && matches!(&r.type_name, TSTypeName::IdentifierReference(id)
                            if matches!(scopes.resolve_binding(scope, &id.name), Some(Binding::Erased(_)))) =>
                {
                    TypeRef::ident(r.type_name.to_string())
                }
                other => convert_ts_type_with_arena(other, scope, scopes, diag, docs),
            };
            TypeRef::IndexedAccess(Box::new(object), Box::new(index))
        }
        TSType::TSInferType(_) => {
            diag.warn("Infer types are not supported, reading as an untyped value");
            TypeRef::Unresolved("infer type".to_string())
        }
        TSType::TSTypeOperatorType(op) => {
            match op.operator {
                TSTypeOperatorOperator::Readonly | TSTypeOperatorOperator::Unique => {
                    convert_ts_type_with_arena(&op.type_annotation, scope, scopes, diag, docs)
                }
                TSTypeOperatorOperator::Keyof => TypeRef::KeyOf(Box::new(
                    convert_ts_type_with_arena(&op.type_annotation, scope, scopes, diag, docs),
                )),
            }
        }
        TSType::TSTypePredicate(_) => TypeRef::Boolean,
        TSType::TSTypeQuery(_) => {
            diag.warn("typeof type queries are not supported, reading as an untyped value");
            TypeRef::Unresolved("typeof query".to_string())
        }
        TSType::TSImportType(_) => {
            diag.warn("Import types are not supported, reading as an untyped value");
            TypeRef::Unresolved("import type".to_string())
        }
        TSType::TSThisType(_) => TypeRef::Unresolved("this".to_string()),

        // TSNamedTupleMember is also a direct variant of TSType via inherit_variants
        TSType::TSNamedTupleMember(member) => {
            convert_tuple_element(&member.element_type, scope, scopes, diag, docs)
        }

        TSType::TSParenthesizedType(paren) => {
            convert_ts_type_with_arena(&paren.type_annotation, scope, scopes, diag, docs)
        }

        // JSDoc types
        TSType::JSDocNullableType(nullable) => {
            // JSDoc `?T` / `T?` is `T | null`.
            let inner = convert_ts_type_with_arena(&nullable.type_annotation, scope, scopes, diag, docs);
            TypeRef::union([inner, TypeRef::Null])
        }
        TSType::JSDocNonNullableType(non_nullable) => {
            convert_ts_type_with_arena(&non_nullable.type_annotation, scope, scopes, diag, docs)
        }
        TSType::JSDocUnknownType(_) => TypeRef::Any,
    }
}

/// Convert a type reference.
///
/// Most named type references — built-in JS classes, user-declared
/// types, in-scope generic parameters, `Promise<T>`, qualified paths
/// — flow through `TypeRef::Reference`. Resolution happens at codegen
/// time against the scope chain (mirroring TypeScript's name lookup):
/// user declarations shadow built-ins, and in-scope generic
/// parameters (recorded as `Binding::TypeParam` in the scope chain)
/// lower to bare Rust idents while declared types lower through the
/// type arena.
///
/// A few constructs *are* desugared at parse time because they're
/// purely TS utility-type sugar with no JS runtime presence:
///
/// * `Boolean` / `Number` / `String` / `Object` / `Symbol` (capital-
///   letter "wrapper" keyword aliases) → primitive variants.
/// * `Partial` / `Required` / ... `Awaited` (utility types that don't
///   produce new runtime types) → identity on their first type
///   argument.
/// * `Function` (the legacy global `Function` type alias) → an
///   `(args) => any` function type.
fn convert_type_reference(
    type_ref: &TSTypeReference<'_>,
    scope: ScopeId,
    scopes: &mut ScopeArena,
    diag: &mut DiagnosticCollector,
    docs: Option<&DocComments<'_>>,
) -> TypeRef {
    let (head, segments) = collect_type_name_path(&type_ref.type_name);

    let type_args: Vec<TypeRef> = type_ref
        .type_arguments
        .as_ref()
        .map(|args| {
            args.params
                .iter()
                .map(|t| convert_ts_type_with_arena(t, scope, scopes, diag, docs))
                .collect()
        })
        .unwrap_or_default();

    if segments.is_empty() {
        match head.as_str() {
            // `Array<T>` / `ReadonlyArray<T>` are the same TS type as
            // `T[]`, so they normalise to the same IR. `ArrayLike<T>` is
            // a distinct type and keeps its reference form (the JS
            // array-handle lowering); a bare `Array` does too.
            "Array" | "ReadonlyArray" if type_args.len() == 1 => {
                return TypeRef::Array(Box::new(type_args.into_iter().next().unwrap()));
            }
            "ArrayBufferView" => {
                let shared = crate::ir::SharedMemory::of_typed_array_args(&type_args);
                return TypeRef::ArrayBufferView(shared);
            }
            "Boolean" => return TypeRef::Boolean,
            "Number" => return TypeRef::Number,
            "String" => return TypeRef::String,
            "Object" => return TypeRef::Object,
            "PropertyKey" => return TypeRef::PropertyKey,
            "Symbol" => return TypeRef::Symbol,

            "Function" => {
                return TypeRef::Function(crate::ir::FunctionSig {
                    params: vec![],
                    return_type: Box::new(TypeRef::Any),
                });
            }

            // The object and union utilities stay references for
            // `parse::eval`; these have no evaluation and approximate to
            // their first argument.
            "ReturnType"
            | "Parameters"
            | "ConstructorParameters"
            | "InstanceType"
            | "ThisParameterType"
            | "OmitThisParameter"
            | "ThisType"
            | "Awaited" => {
                return type_args.into_iter().next().unwrap_or(TypeRef::Object);
            }
            _ => {}
        }
    }

    // Declared types are not resolved here — codegen disambiguates them
    // from in-scope generic parameters at emit time. Erased type
    // parameters are the exception: they are bound before their body is
    // converted and read as their primitive from the IR onwards.
    if segments.is_empty() && type_args.is_empty() {
        if let Some(Binding::Erased(erasure)) = scopes.resolve_binding(scope, &head) {
            return erasure.type_ref();
        }
    }
    let mut path = vec![head];
    path.extend(segments);
    TypeRef::Reference {
        segments: path,
        generic_args: type_args,
    }
}

/// Whether [`convert_type_reference`] reads a reference to the global
/// `name` itself, whatever declares it: no declaration of the name is
/// what such a reference names.
pub(crate) fn reads_by_name(name: &str) -> bool {
    matches!(
        name,
        "Array"
            | "ReadonlyArray"
            | "ArrayBufferView"
            | "Boolean"
            | "Number"
            | "String"
            | "Object"
            | "PropertyKey"
            | "Symbol"
            | "Function"
            | "ReturnType"
            | "Parameters"
            | "ConstructorParameters"
            | "InstanceType"
            | "ThisParameterType"
            | "OmitThisParameter"
            | "ThisType"
            | "Awaited"
    )
}

/// Convert a `TSTypeName` into its head identifier and any qualified
/// path segments (`A.B.C` → `("A", ["B", "C"])`).
pub(crate) fn collect_type_name_path(type_name: &TSTypeName<'_>) -> (String, Vec<String>) {
    match type_name {
        TSTypeName::IdentifierReference(ident) => (ident.name.to_string(), Vec::new()),
        TSTypeName::QualifiedName(qualified) => {
            let (head, mut segments) = collect_type_name_path(&qualified.left);
            segments.push(qualified.right.name.to_string());
            (head, segments)
        }
        TSTypeName::ThisExpression(_) => ("this".to_string(), Vec::new()),
    }
}

/// Notes the names in the path of each `typeof` type query of `program`,
/// wherever it is written: a walk of the file, so that no conversion of
/// a type has to hand them on. A query names a value by another name
/// through an alias, so the walk notes those too: a renamed import or
/// export, a default one, and an `import F = A.B`.
pub(crate) fn note_type_queries(program: &Program<'_>, scopes: &mut ScopeArena) {
    struct Queries<'s>(&'s mut ScopeArena);

    /// Whether `ty` is a type query, or an indexed access into one.
    fn indexes_query(ty: &TSType<'_>) -> bool {
        match ty {
            TSType::TSParenthesizedType(paren) => indexes_query(&paren.type_annotation),
            TSType::TSIndexedAccessType(access) => indexes_query(&access.object_type),
            TSType::TSTypeQuery(_) => true,
            _ => false,
        }
    }

    impl<'a> oxc_ast_visit::Visit<'a> for Queries<'_> {
        fn visit_ts_type_query(&mut self, query: &TSTypeQuery<'a>) {
            match &query.expr_name {
                // `typeof import("m").a.b` reads `a` of the module.
                TSTypeQueryExprName::TSImportType(import) => {
                    let mut qualifier = import.qualifier.as_ref();
                    while let Some(q) = qualifier {
                        qualifier = match q {
                            TSImportTypeQualifier::Identifier(id) => {
                                self.0.note_queried([id.name.to_string()]);
                                None
                            }
                            TSImportTypeQualifier::QualifiedName(name) => {
                                self.0.note_queried([name.right.name.to_string()]);
                                Some(&name.left)
                            }
                        };
                    }
                }
                name => {
                    if let Some(name) = name.as_ts_type_name() {
                        let (head, rest) = collect_type_name_path(name);
                        self.0.note_queried(std::iter::once(head).chain(rest));
                    }
                }
            }
            oxc_ast_visit::walk::walk_ts_type_query(self, query);
        }

        // `(typeof globalThis)["a"]` reads `a` as `typeof globalThis.a` does.
        fn visit_ts_indexed_access_type(&mut self, access: &TSIndexedAccessType<'a>) {
            if let TSType::TSLiteralType(index) = &access.index_type {
                if let TSLiteral::StringLiteral(name) = &index.literal {
                    if indexes_query(&access.object_type) {
                        self.0.note_queried([name.value.to_string()]);
                    }
                }
            }
            oxc_ast_visit::walk::walk_ts_indexed_access_type(self, access);
        }

        fn visit_import_specifier(&mut self, import: &ImportSpecifier<'a>) {
            (self.0).note_alias(&import.local.name, [import.imported.name().to_string()]);
        }

        fn visit_import_default_specifier(&mut self, import: &ImportDefaultSpecifier<'a>) {
            self.0
                .note_alias(&import.local.name, ["default".to_string()]);
        }

        fn visit_export_specifier(&mut self, export: &ExportSpecifier<'a>) {
            (self.0).note_alias(&export.exported.name(), [export.local.name().to_string()]);
        }

        fn visit_export_default_declaration(&mut self, export: &ExportDefaultDeclaration<'a>) {
            if let ExportDefaultDeclarationKind::Identifier(id) = &export.declaration {
                self.0.note_alias("default", [id.name.to_string()]);
            }
            oxc_ast_visit::walk::walk_export_default_declaration(self, export);
        }

        fn visit_ts_import_equals_declaration(&mut self, import: &TSImportEqualsDeclaration<'a>) {
            let path = match &import.module_reference {
                TSModuleReference::IdentifierReference(id) => vec![id.name.to_string()],
                TSModuleReference::QualifiedName(name) => {
                    let (head, mut rest) = collect_type_name_path(&name.left);
                    rest.insert(0, head);
                    rest.push(name.right.name.to_string());
                    rest
                }
                TSModuleReference::ExternalModuleReference(_) => Vec::new(),
            };
            self.0.note_alias(&import.id.name, path);
        }
    }

    oxc_ast_visit::Visit::visit_program(&mut Queries(scopes), program);
}

/// Convert a tuple element to a `TypeRef`.
fn convert_tuple_element(
    elem: &TSTupleElement<'_>,
    scope: ScopeId,
    scopes: &mut ScopeArena,
    diag: &mut DiagnosticCollector,
    docs: Option<&DocComments<'_>>,
) -> TypeRef {
    match elem {
        TSTupleElement::TSNamedTupleMember(member) => {
            convert_tuple_element(&member.element_type, scope, scopes, diag, docs)
        }
        TSTupleElement::TSRestType(rest) => {
            convert_ts_type_with_arena(&rest.type_annotation, scope, scopes, diag, docs)
        }
        // An optional element reads as `T | undefined`; a tuple has no
        // declaration to hold the `?`.
        TSTupleElement::TSOptionalType(opt) => {
            let inner = convert_ts_type_with_arena(&opt.type_annotation, scope, scopes, diag, docs);
            TypeRef::union([inner, TypeRef::Undefined])
        }
        // All remaining variants are TSType variants flattened by inherit_variants!
        other => match other.as_ts_type() {
            Some(ts_type) => convert_ts_type_with_arena(ts_type, scope, scopes, diag, docs),
            None => {
                diag.warn("Unsupported tuple element type");
                TypeRef::Any
            }
        },
    }
}

fn object_props(
    lit: &TSTypeLiteral<'_>,
    scope: ScopeId,
    scopes: &mut ScopeArena,
    diag: &mut DiagnosticCollector,
    docs: Option<&DocComments<'_>>,
) -> Vec<crate::ir::ObjectProp> {
    lit.members
        .iter()
        .filter_map(|member| {
            let prop = match member {
                TSSignature::TSPropertySignature(prop) => prop,
                TSSignature::TSMethodSignature(method) => {
                    return Some(crate::ir::ObjectProp {
                        name: inline_prop_name(member)?,
                        type_ref: TypeRef::Function(crate::ir::FunctionSig {
                            params: convert_formal_params_with_arena(
                                &method.params,
                                scope,
                                scopes,
                                diag,
                                docs,
                            ),
                            return_type: Box::new(method.return_type.as_ref().map_or(
                                TypeRef::Void,
                                |rt| {
                                    convert_ts_type_with_arena(
                                        &rt.type_annotation,
                                        scope,
                                        scopes,
                                        diag,
                                        docs,
                                    )
                                },
                            )),
                        }),
                        optional: true,
                        readonly: false,
                        doc: prop_doc(docs, method.span.start),
                    })
                }
                _ => return None,
            };
            Some(crate::ir::ObjectProp {
                name: crate::parse::members::property_key_name(&prop.key)?,
                type_ref: prop.type_annotation.as_ref().map_or(TypeRef::Any, |ann| {
                    convert_ts_type_with_arena(&ann.type_annotation, scope, scopes, diag, docs)
                }),
                optional: prop.optional,
                readonly: prop.readonly,
                doc: prop_doc(docs, prop.span.start),
            })
        })
        .collect()
}

/// The JSDoc of an inline object type's member at `span_start`, unless it
/// held only tags.
fn prop_doc(docs: Option<&DocComments<'_>>, span_start: u32) -> Option<String> {
    docs?.for_span(span_start).filter(|d| !d.trim().is_empty())
}

/// The name of an inline object type's member that reads as a property: a
/// property, or an optional method, which is an optional property of
/// function type (see `optional_methods_as_properties`).
fn inline_prop_name(member: &TSSignature<'_>) -> Option<String> {
    match member {
        TSSignature::TSPropertySignature(p) => crate::parse::members::property_key_name(&p.key),
        TSSignature::TSMethodSignature(m)
            if m.optional
                && m.kind == TSMethodSignatureKind::Method
                && m.type_parameters.is_none() =>
        {
            crate::parse::members::property_key_name(&m.key)
        }
        _ => None,
    }
}

/// An inline object type the IR producer can name: properties only, as an
/// [`TypeRef::ObjectLiteral`], a lone index signature, as a `Record`, or
/// a lone call signature, as the function type it writes.
fn inline_object(
    lit: &TSTypeLiteral<'_>,
    scope: ScopeId,
    scopes: &mut ScopeArena,
    diag: &mut DiagnosticCollector,
    docs: Option<&DocComments<'_>>,
) -> Option<TypeRef> {
    if let Some(call) = lone_call_signature(&lit.members) {
        let sig = convert_call_signature(call, scope, scopes, diag, docs);
        return Some(TypeRef::Function(sig));
    }
    if let [TSSignature::TSIndexSignature(idx)] = lit.members.as_slice() {
        let key = convert_ts_type_with_arena(
            &idx.parameter.type_annotation.type_annotation,
            scope,
            scopes,
            diag,
            docs,
        );
        let value = convert_ts_type_with_arena(
            &idx.type_annotation.type_annotation,
            scope,
            scopes,
            diag,
            docs,
        );
        return Some(TypeRef::generic("Record", vec![key, value]));
    }
    let mut names = std::collections::HashSet::new();
    let props_only = !lit.members.is_empty()
        && lit
            .members
            .iter()
            .all(|m| inline_prop_name(m).is_some_and(|name| names.insert(name)));
    props_only.then(|| TypeRef::ObjectLiteral(object_props(lit, scope, scopes, diag, docs)))
}

/// Convert a `TSFunctionType` to our IR `FunctionSig`.
///
/// Function-type literals may declare their own type parameters
/// (`<T>(x: T) => T`); those go into a fresh child scope so the
/// inner `T` shadows any outer one for the duration of the
/// conversion. The child scope is purely transient — function-type
/// literals have no IR node to attach a `body_scope` to.
fn convert_function_type(
    func: &TSFunctionType<'_>,
    scope: ScopeId,
    scopes: &mut ScopeArena,
    diag: &mut DiagnosticCollector,
    docs: Option<&DocComments<'_>>,
) -> crate::ir::FunctionSig {
    function_sig(
        func.type_parameters.as_ref(),
        &func.params,
        Some(&func.return_type),
        scope,
        scopes,
        diag,
        docs,
    )
}

/// The call signature that is all an object type's body declares: `{ (x:
/// T): R }` is the function type `(x: T) => R`. Not one with type
/// parameters of its own, which nothing binds.
pub(crate) fn lone_call_signature<'a, 'b>(
    members: &'a [TSSignature<'b>],
) -> Option<&'a TSCallSignatureDeclaration<'b>> {
    match members {
        [TSSignature::TSCallSignatureDeclaration(call)] if call.type_parameters.is_none() => {
            Some(call)
        }
        _ => None,
    }
}

/// The function type a call signature writes, read as
/// [`convert_function_type`] reads `(x: T) => R`. A result left off is
/// `any`.
pub(crate) fn convert_call_signature(
    call: &TSCallSignatureDeclaration<'_>,
    scope: ScopeId,
    scopes: &mut ScopeArena,
    diag: &mut DiagnosticCollector,
    docs: Option<&DocComments<'_>>,
) -> crate::ir::FunctionSig {
    function_sig(
        None,
        &call.params,
        call.return_type.as_deref(),
        scope,
        scopes,
        diag,
        docs,
    )
}

fn function_sig(
    type_parameters: Option<&oxc_allocator::Box<'_, TSTypeParameterDeclaration<'_>>>,
    params: &FormalParameters<'_>,
    return_type: Option<&TSTypeAnnotation<'_>>,
    scope: ScopeId,
    scopes: &mut ScopeArena,
    diag: &mut DiagnosticCollector,
    docs: Option<&DocComments<'_>>,
) -> crate::ir::FunctionSig {
    let inner_scope = if type_parameters.is_some() {
        let child = scopes.create_child(scope);
        let mut type_params = convert_type_params(type_parameters, diag);
        scopes.bind_type_params(child, &mut type_params);
        child
    } else {
        scope
    };

    let params = convert_formal_params_with_arena(params, inner_scope, scopes, diag, docs);
    let return_type = return_type.map_or(TypeRef::Any, |ann| {
        convert_ts_type_with_arena(&ann.type_annotation, inner_scope, scopes, diag, docs)
    });

    crate::ir::FunctionSig {
        params,
        return_type: Box::new(return_type),
    }
}

/// Convert oxc `FormalParameters` to our IR `Param` list, scoped at
/// the given `ScopeId` for nested type resolution.
pub fn convert_formal_params_scoped(
    params: &FormalParameters<'_>,
    scope: ScopeId,
    ctx: &mut ParseCtx<'_, '_>,
) -> Vec<crate::ir::Param> {
    convert_formal_params_with_arena(params, scope, ctx.scopes, ctx.diag, Some(ctx.docs))
}

pub(crate) fn convert_formal_params_with_arena(
    params: &FormalParameters<'_>,
    scope: ScopeId,
    scopes: &mut ScopeArena,
    diag: &mut DiagnosticCollector,
    docs: Option<&DocComments<'_>>,
) -> Vec<crate::ir::Param> {
    let mut result = Vec::new();
    for (i, param) in params.items.iter().enumerate() {
        if let Some(ann) = &param.type_annotation {
            note_key_param(&ann.type_annotation, i, scope, scopes);
        }
        let raw = binding_pattern_name(&param.pattern);
        let name = raw
            .as_deref()
            .map(to_snake_case)
            .unwrap_or_else(|| format!("arg{i}"));

        let type_ref = param
            .type_annotation
            .as_ref()
            .map(|ann| convert_ts_type_with_arena(&ann.type_annotation, scope, scopes, diag, docs))
            .unwrap_or(TypeRef::Any);

        result.push(crate::ir::Param {
            js_name: raw.filter(|r| *r != name),
            name,
            type_ref,
            optional: param.optional || param.initializer.is_some(),
            variadic: false,
            slice_mode: None,
        });
    }

    if let Some(rest) = &params.rest {
        let name = binding_pattern_name(&rest.rest.argument).unwrap_or_else(|| "rest".to_string());

        let type_ref = rest
            .type_annotation
            .as_ref()
            .map(|ann| convert_ts_type_with_arena(&ann.type_annotation, scope, scopes, diag, docs))
            .unwrap_or(TypeRef::Array(Box::new(TypeRef::Any)));

        result.push(crate::ir::Param {
            name,
            js_name: None,
            type_ref,
            optional: false,
            variadic: true,
            slice_mode: None,
        });
    }

    result
}

/// Note parameter `i` of the signature at `scope` when it is typed by
/// exactly a `keyof` type parameter of the signature.
pub(crate) fn note_key_param(ty: &TSType<'_>, i: usize, scope: ScopeId, scopes: &mut ScopeArena) {
    let TSType::TSTypeReference(r) = ty else {
        return;
    };
    let TSTypeName::IdentifierReference(id) = &r.type_name else {
        return;
    };
    if r.type_arguments.is_none() && scopes.is_key(scope, &id.name) {
        scopes.note_key_param(scope, i, id.name.to_string());
    }
}

/// Extract a name from a binding pattern (only handles simple identifier patterns).
pub(crate) fn binding_pattern_name(pattern: &BindingPattern<'_>) -> Option<String> {
    match pattern {
        BindingPattern::BindingIdentifier(ident) => Some(ident.name.to_string()),
        _ => None,
    }
}

/// Convert a `TSLiteralType` to our IR `TypeRef`.
fn convert_literal_type(lit: &TSLiteralType<'_>, _diag: &mut DiagnosticCollector) -> TypeRef {
    match &lit.literal {
        TSLiteral::BooleanLiteral(b) => TypeRef::BooleanLiteral(b.value),
        TSLiteral::NumericLiteral(n) => TypeRef::NumberLiteral(n.value, Width::default()),
        TSLiteral::StringLiteral(s) => TypeRef::StringLiteral(s.value.to_string()),
        TSLiteral::BigIntLiteral(_) => TypeRef::BigInt,
        TSLiteral::TemplateLiteral(_) => TypeRef::String,
        // `-` is the only prefix operator TypeScript allows in a literal type.
        TSLiteral::UnaryExpression(u) => match &u.argument {
            Expression::NumericLiteral(n) if u.operator == UnaryOperator::UnaryNegation => {
                TypeRef::NumberLiteral(-n.value, Width::default())
            }
            Expression::BigIntLiteral(_) => TypeRef::BigInt,
            _ => TypeRef::Number,
        },
    }
}

/// An intersection whose inline object types only brand it, which drops
/// their members.
pub(crate) fn warn_branded(parts: &[TypeRef], diag: &mut DiagnosticCollector) {
    let dropped = parts
        .iter()
        .any(|t| matches!(t, TypeRef::ObjectLiteral(props) if !props.is_empty()));
    if dropped {
        diag.warn(format!(
            "`{}` reads without its inline object type, whose members are dropped",
            TypeRef::Intersection(parts.to_vec()).format_ts()
        ));
    }
}

/// A primitive or a literal of one.
pub(crate) fn primitive(t: &TypeRef) -> bool {
    matches!(
        t,
        TypeRef::String
            | TypeRef::Number
            | TypeRef::Boolean
            | TypeRef::BigInt
            | TypeRef::Symbol
            | TypeRef::StringLiteral(_)
            | TypeRef::NumberLiteral(..)
            | TypeRef::BooleanLiteral(_)
    )
}

/// Normalise an intersection: inline nested `&`, drop repeats and the
/// identity elements `unknown` and `object` (which an inline `{ … }`
/// lowers to), since `A & object` is `A`; `any` absorbs the whole thing as
/// in TypeScript. One survivor is returned bare, so `Options & { field:
/// Required }` is `Options` wherever it is not hoisted to an interface;
/// none is `object`. Several survivors stay an `Intersection` for codegen
/// to bound.
pub(crate) fn simplify_intersection(types: Vec<TypeRef>) -> TypeRef {
    fn flatten(types: Vec<TypeRef>, out: &mut Vec<TypeRef>) -> bool {
        for ty in types {
            match ty {
                TypeRef::Intersection(inner) => {
                    if flatten(inner, out) {
                        return true;
                    }
                }
                TypeRef::Any => return true,
                TypeRef::Object | TypeRef::Unknown => {}
                other if out.contains(&other) => {}
                other => out.push(other),
            }
        }
        false
    }
    let mut members = Vec::new();
    if flatten(types, &mut members) {
        return TypeRef::Any;
    }
    match members.len() {
        0 => TypeRef::Object,
        1 => members.pop().unwrap(),
        _ => TypeRef::Intersection(members),
    }
}

/// Convert `TSTypeParameterDeclaration` to our IR `TypeParam` list.
pub fn convert_type_params(
    type_params: Option<&oxc_allocator::Box<'_, TSTypeParameterDeclaration<'_>>>,
    diag: &mut DiagnosticCollector,
) -> Vec<crate::ir::TypeParam> {
    type_params
        .map(|tp| {
            tp.params
                .iter()
                .map(|p| crate::ir::TypeParam {
                    name: p.name.to_string(),
                    constraint: p.constraint.as_ref().map(|c| convert_ts_type(c, diag)),
                    default: p.default.as_ref().map(|d| convert_ts_type(d, diag)),
                })
                .collect()
        })
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn generic_array_spellings_normalise_to_array() {
        let (module, gctx) = crate::parse_source(
            "declare function f(a: Array<string>, b: ReadonlyArray<number>, c: ArrayLike<string>, d: Array<string, number>): void;",
            None,
        )
        .unwrap();
        let decl = gctx.get_type(module.types[0]);
        let crate::ir::TypeKind::Function(f) = &decl.kind else {
            panic!("expected function");
        };
        assert_eq!(
            f.params[0].type_ref,
            TypeRef::Array(Box::new(TypeRef::String))
        );
        assert_eq!(
            f.params[1].type_ref,
            TypeRef::Array(Box::new(TypeRef::Number))
        );
        // `ArrayLike<T>` is a distinct TS type and keeps its reference
        // form; a malformed two-argument `Array<..>` does too.
        assert_eq!(
            f.params[2].type_ref,
            TypeRef::generic("ArrayLike", vec![TypeRef::String])
        );
        assert_eq!(
            f.params[3].type_ref,
            TypeRef::generic("Array", vec![TypeRef::String, TypeRef::Number])
        );
    }

    #[test]
    fn unions_parse_to_normal_form() {
        let (module, gctx) = crate::parse_source(
            "type MaybeStr = string | null;
             declare function f(a: ?string, b: (string | null) | undefined | null, c: null | undefined, d: MaybeStr | undefined, e?: string, f2: [number, string?], g: number | void): void;",
            None,
        )
        .unwrap();
        let f = module
            .types
            .iter()
            .find_map(|id| match &gctx.get_type(*id).kind {
                crate::ir::TypeKind::Function(f) => Some(f),
                _ => None,
            })
            .unwrap();
        let ty = |i: usize| &f.params[i].type_ref;
        let s = || TypeRef::String;
        assert_eq!(*ty(0), TypeRef::union([s(), TypeRef::Null]));
        assert_eq!(
            *ty(1),
            TypeRef::union([s(), TypeRef::Null, TypeRef::Undefined])
        );
        assert_eq!(*ty(2), TypeRef::union([TypeRef::Null, TypeRef::Undefined]));
        assert_eq!(
            *ty(3),
            TypeRef::union([TypeRef::ident("MaybeStr"), TypeRef::Undefined])
        );
        // `?` is the parameter's, not the type's.
        assert_eq!(*ty(4), s());
        assert!(f.params[4].optional);
        assert_eq!(
            *ty(5),
            TypeRef::Tuple(vec![
                TypeRef::Number,
                TypeRef::union([s(), TypeRef::Undefined])
            ])
        );
        assert_eq!(
            *ty(6),
            TypeRef::union([TypeRef::Number, TypeRef::Undefined])
        );
    }

    #[test]
    fn default_initializer_makes_a_parameter_optional() {
        let (module, gctx) =
            crate::parse_source("declare function f(a: number, b = 2): void;", None).unwrap();
        let crate::ir::TypeKind::Function(f) = &gctx.get_type(module.types[0]).kind else {
            panic!("expected function");
        };
        assert!(!f.params[0].optional);
        assert!(f.params[1].optional);
    }

    #[test]
    fn simplify_intersection_drops_identity_members_and_repeats() {
        let a = TypeRef::ident("A");
        let b = TypeRef::ident("B");
        assert_eq!(
            simplify_intersection(vec![a.clone(), TypeRef::Object, TypeRef::Unknown]),
            a
        );
        assert_eq!(simplify_intersection(vec![a.clone(), a.clone()]), a);
        assert_eq!(
            simplify_intersection(vec![TypeRef::Object, TypeRef::Unknown]),
            TypeRef::Object
        );
        assert_eq!(
            simplify_intersection(vec![
                a.clone(),
                TypeRef::Intersection(vec![b.clone(), TypeRef::Object])
            ]),
            TypeRef::Intersection(vec![a, b])
        );
    }

    #[test]
    fn simplify_intersection_any_absorbs() {
        assert_eq!(
            simplify_intersection(vec![TypeRef::ident("A"), TypeRef::Any]),
            TypeRef::Any
        );
    }
}
