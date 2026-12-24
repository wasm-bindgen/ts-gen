//! The global scope every model starts from: the built-in types.

use crate::context::GlobalContext;
use crate::ir::{
    InterfaceClassification, InterfaceDecl, Module, ModuleContext, TypeAliasDecl, TypeDeclaration,
    TypeKind, TypeRef,
};
use crate::parse::scope::ScopeId;

impl Module {
    /// A module declaring nothing, over a global scope of the built-in
    /// types (js_sys globals, web platform types), which every input's
    /// globals join.
    pub(crate) fn new(gctx: &mut GlobalContext) -> Self {
        let global_scope = gctx.create_root_scope();
        populate_builtin_scope(gctx, global_scope);
        Module {
            types: Vec::new(),
            global_scope,
            file_scopes: Vec::new(),
            file_roots: Vec::new(),
            module_roots: Vec::new(),
        }
    }
}

/// The global names that are built in: the JS standard library's classes,
/// the names js-sys gives its own types, and the web platform's types. Each
/// is an opaque interface until an input declares it, so a reference to one
/// names a lib type rather than nothing. The order is the order of their
/// ids.
const BUILTINS: [&[&str]; 3] = [STANDARD, JS_SYS, WEB];

/// The globals of TypeScript's own lib, which every input read beside a
/// lib has.
const STANDARD: &[&str] = &[
    "AggregateError",
    "Array",
    "ArrayBuffer",
    "AsyncGenerator",
    "AsyncIterator",
    "BigInt",
    "BigInt64Array",
    "BigUint64Array",
    "Boolean",
    "DataView",
    "Date",
    "Error",
    "EvalError",
    "Float32Array",
    "Float64Array",
    "Function",
    "Generator",
    "Int16Array",
    "Int32Array",
    "Int8Array",
    "Iterator",
    "Map",
    "Number",
    "Object",
    "Promise",
    "Proxy",
    "RangeError",
    "ReferenceError",
    "RegExp",
    "Set",
    "SharedArrayBuffer",
    "Symbol",
    "SyntaxError",
    "TypeError",
    "Uint16Array",
    "Uint32Array",
    "Uint8Array",
    "Uint8ClampedArray",
    "WeakMap",
    "WeakRef",
    "WeakSet",
    "URIError",
];

const JS_SYS: &[&str] = &[
    "ArrayTuple",
    "Global",
    "IteratorNext",
    "JsNullable",
    "JsOption",
    "JsString",
    "Nullable",
    "Undefined",
    "UriError",
];

/// The web platform's, which an environment's lib declares, or the input.
const WEB: &[&str] = &[
    "AbortController",
    "AbortSignal",
    "Blob",
    "Crypto",
    "CryptoKey",
    "DOMException",
    "Event",
    "EventTarget",
    "File",
    "FormData",
    "Headers",
    "ReadableStream",
    "Request",
    "Response",
    "SubtleCrypto",
    "TextDecoder",
    "TextEncoder",
    "TransformStream",
    "URL",
    "URLSearchParams",
    "WebSocket",
    "Worker",
    "WritableStream",
];

/// Whether `name` is a built-in of TypeScript's own lib.
pub(crate) fn is_standard(name: &str) -> bool {
    STANDARD.contains(&name)
}

/// Register the built-in names in `scope`, with the lib's `Intl` namespace.
fn populate_builtin_scope(gctx: &mut GlobalContext, scope: ScopeId) {
    for &name in BUILTINS.iter().copied().flatten() {
        insert_builtin(gctx, scope, name);
    }
    populate_intl_namespace(gctx, scope);
}

/// The global `Intl` namespace of TypeScript's lib, holding two of the
/// lib's aliases, which lower as aliases do. Its other members name no
/// declaration, and read as lib types by their qualified paths
/// (`Intl.Locale`). A global `declare namespace Intl` in an input merges
/// into it, as it does with the lib's.
///
/// `LocalesArgument` is the lib's `UnicodeBCP47LocaleIdentifier | Locale |
/// readonly (UnicodeBCP47LocaleIdentifier | Locale)[] | undefined` without
/// its `Locale` arms, so its list is a `string[]` and lowers like any other.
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
            call: Vec::new(),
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
