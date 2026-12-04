//! The global scope every model starts from: the built-in types.

use crate::context::GlobalContext;
use crate::ir::{
    InterfaceClassification, InterfaceDecl, Module, ModuleContext, TypeAliasDecl, TypeDeclaration,
    TypeKind, TypeRef,
};
use crate::scope::ScopeId;

impl Module {
    /// A module declaring nothing, over a global scope of the built-in
    /// types (js_sys globals, web platform types), which every input's
    /// globals join.
    pub fn new(gctx: &mut GlobalContext, lib_name: Option<&str>) -> Self {
        let global_scope = gctx.create_root_scope();
        populate_builtin_scope(gctx, global_scope);
        Module {
            types: Vec::new(),
            lib_name: lib_name.map(str::to_string),
            global_scope,
            file_scopes: Vec::new(),
            file_roots: Vec::new(),
            module_roots: Vec::new(),
        }
    }
}

/// Populate the builtin scope with well-known global JS type names.
///
/// These are types that exist in every TypeScript environment without imports:
/// Array, Map, Set, Promise, Error, Date, typed arrays, etc.
/// The parser recognizes most of these and maps them to TypeRef variants directly,
/// but registering them in the builtin scope ensures that scope resolution
/// correctly identifies them as built-in rather than unresolved.
fn populate_builtin_scope(gctx: &mut GlobalContext, scope: ScopeId) {
    // js_sys types: real types available via `use js_sys::*`.
    // Registered as opaque interfaces — resolve_alias won't look through them.
    for &name in crate::external_map::JS_SYS_RESERVED {
        insert_builtin(gctx, scope, name);
    }

    // Web platform built-in types (ReadableStream, Request, etc.) and
    // js_sys classes spelled differently in Rust. Registered as opaque
    // interfaces — codegen emits them as bare identifiers aliased through
    // the external map's defaults, `--external`, or input files.
    let defaults = crate::external_map::WEB_SYS_DEFAULTS
        .iter()
        .chain(crate::external_map::JS_SYS_RENAMES);
    for (name, _) in defaults {
        insert_builtin(gctx, scope, name);
    }

    populate_intl_namespace(gctx, scope);
}

/// The global `Intl` namespace of TypeScript's lib, holding the lib aliases
/// js-sys has no type for, which lower as aliases do. Its other members
/// name no declaration: the external map's defaults resolve the
/// `js_sys::Intl` types by their qualified paths (`Intl.Locale`). A global
/// `declare namespace Intl` in an input merges into it, as it does with the
/// lib's.
///
/// `LocalesArgument` is the lib's `UnicodeBCP47LocaleIdentifier | Locale |
/// readonly (UnicodeBCP47LocaleIdentifier | Locale)[] | undefined` without
/// its `Locale` arms, so its list is a `string[]` and lowers like any other.
/// An `Intl::Locale` is passed by its `to_string()`. The aliases are builtins,
/// so an `--external` mapping of their path replaces them (see
/// [`GlobalContext::resolve_path`]); `LocalesArgument` names its locale by
/// path for a mapping of `Intl.UnicodeBCP47LocaleIdentifier` to reach it.
fn populate_intl_namespace(gctx: &mut GlobalContext, global: ScopeId) {
    let intl = gctx.create_child_scope(global);
    gctx.scopes
        .insert_namespace(global, "Intl".to_string(), intl);
    let aliases = [
        ("UnicodeBCP47LocaleIdentifier", TypeRef::String),
        (
            "LocalesArgument",
            TypeRef::union([
                TypeRef::Reference {
                    segments: vec![
                        "Intl".to_string(),
                        "UnicodeBCP47LocaleIdentifier".to_string(),
                    ],
                    generic_args: vec![],
                },
                TypeRef::Array(Box::new(TypeRef::String)),
                TypeRef::Undefined,
            ]),
        ),
    ];
    for (name, target) in aliases {
        let type_id = gctx.insert_type(TypeDeclaration {
            kind: TypeKind::TypeAlias(TypeAliasDecl {
                name: name.to_string(),
                type_params: vec![],
                target,
                from_module: None,
                body_scope: intl,
            }),
            module_context: ModuleContext::Global,
            doc: None,
            scope_id: intl,
        });
        gctx.scopes.insert(intl, name.to_string(), type_id);
        gctx.exports.insert(intl, name, name);
        gctx.builtin_type_ids.insert(type_id);
    }
}

/// Register `name` in `scope` as an opaque builtin interface.
fn insert_builtin(gctx: &mut GlobalContext, scope: ScopeId, name: &str) {
    let type_id = gctx.insert_type(TypeDeclaration {
        kind: TypeKind::Interface(InterfaceDecl {
            construct: Vec::new(),
            name: name.to_string(),
            js_name: name.to_string(),
            type_params: vec![],
            extends: vec![],
            members: vec![],
            classification: InterfaceClassification::ClassLike,
            body_scope: scope,
        }),
        module_context: ModuleContext::Global,
        doc: None,
        scope_id: scope,
    });
    gctx.scopes.insert(scope, name.to_string(), type_id);
    gctx.builtin_type_ids.insert(type_id);
}
