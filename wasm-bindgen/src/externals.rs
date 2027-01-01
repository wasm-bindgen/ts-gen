//! External type mapping: resolve imported types to Rust paths.
//!
//! When an imported type can't be resolved by parsing its source file,
//! the external map provides the Rust path to use instead.
//!
//! ## CLI format
//!
//! ```text
//! --external "node:*=node_sys::*"              # wildcard module mapping
//! --external "Blob=::web_sys::Blob"            # explicit type mapping
//! --external "node:buffer=node_buffer_sys"     # specific module mapping
//! --external "Intl.Locale=my_intl::Locale"     # qualified type mapping
//! --external "Intl.*=my_intl::*"               # wildcard namespace mapping
//! --external "Fetcher<T>=::worker::Fetcher"    # generic type mapping
//! ```
//!
//! Multiple mappings can be comma-separated or specified with multiple flags.

use std::collections::{HashMap, HashSet};

use crate::naming::{module_path, rustify, Kind};

/// A resolved Rust path for an external type.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RustPath {
    /// The full Rust path (e.g. `::web_sys::Blob`, `node_sys::buffer::Blob`)
    pub path: String,
}

/// Maps TypeScript module specifiers and type names to Rust paths.
#[derive(Clone, Debug, Default)]
pub struct ExternalMap {
    /// Explicit type mappings from `--external`: `"Blob" → "::web_sys::Blob"`,
    /// or by qualified path, `"Intl.Locale" → "my_intl::Locale"`.
    type_map: HashMap<String, String>,
    /// Module mappings: `"node:buffer" → "node_buffer_sys"`
    module_map: HashMap<String, String>,
    /// Wildcard module mappings: `"node:" → "node_sys"`
    /// Stored as (prefix, rust_crate) pairs.
    wildcard_map: Vec<(String, String)>,
    /// Wildcard namespace mappings: `"Intl." → "my_intl"`, longest prefix
    /// first. They map qualified type paths only.
    namespace_wildcard_map: Vec<(String, String)>,
    /// Built-in defaults (web platform types → `::web_sys::...`, the
    /// `js_sys` names whose Rust spelling differs from TS, and the lib's
    /// `Intl.<Name>` types → `::js_sys::Intl::<Name>`). Checked last,
    /// so any user-supplied mapping (explicit or module-based) wins.
    /// Populated by `new()`; cleared in test contexts where bare
    /// behaviour is needed.
    default_type_map: HashMap<String, String>,
    /// Explicitly mapped types declared with parameters (`Fetcher<T>=…`),
    /// whose Rust type is generic: a reference keeps its type arguments.
    generic_types: HashSet<String>,
}

/// js_sys type names reserved by the `use js_sys::*` glob import.
/// User-defined types that collide with these will be renamed.
pub const JS_SYS_RESERVED: &[&str] = &[
    "AggregateError",
    "Array",
    "ArrayBuffer",
    "ArrayTuple",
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
    "Global",
    "Int16Array",
    "Int32Array",
    "Int8Array",
    "Iterator",
    "IteratorNext",
    "JsNullable",
    "JsOption",
    "JsString",
    "Map",
    "Nullable",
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
    "Undefined",
    "UriError",
    "WeakMap",
    "WeakRef",
    "WeakSet",
];

/// `js_sys` classes whose Rust name is not the TS name, so the
/// `use js_sys::*` glob cannot supply them under the TS spelling.
pub const JS_SYS_RENAMES: &[(&str, &str)] = &[("URIError", "::js_sys::UriError")];

/// The `js_sys::Intl` types, which TypeScript's lib declares as members of
/// the global `Intl` namespace: `Intl.<Name>` defaults to
/// `::js_sys::Intl::<Name>`. Like the renames, these need nothing beyond
/// js-sys and survive `--no-web-sys`. js-sys's string enums
/// (`Intl::LocaleMatcher`, …) are left out: TypeScript spells those as
/// literal unions, which lower on their own.
pub const JS_SYS_INTL: &[&str] = &[
    "Collator",
    "CollatorOptions",
    "DateTimeFormat",
    "DateTimeFormatOptions",
    "DateTimeFormatPart",
    "DateTimeRangeFormatPart",
    "DisplayNames",
    "DisplayNamesOptions",
    "Duration",
    "DurationFormat",
    "DurationFormatOptions",
    "DurationFormatPart",
    "ListFormat",
    "ListFormatOptions",
    "ListFormatPart",
    "Locale",
    "LocaleMatcherOptions",
    "NumberFormat",
    "NumberFormatOptions",
    "NumberFormatPart",
    "NumberRangeFormatPart",
    "PluralRules",
    "PluralRulesOptions",
    "RelativeTimeFormat",
    "RelativeTimeFormatOptions",
    "RelativeTimeFormatPart",
    "ResolvedCollatorOptions",
    "ResolvedDateTimeFormatOptions",
    "ResolvedDisplayNamesOptions",
    "ResolvedDurationFormatOptions",
    "ResolvedListFormatOptions",
    "ResolvedNumberFormatOptions",
    "ResolvedPluralRulesOptions",
    "ResolvedRelativeTimeFormatOptions",
    "ResolvedSegmenterOptions",
    "SegmentData",
    "Segmenter",
    "SegmenterOptions",
    "Segments",
    "TextInfo",
    "WeekInfo",
];

/// Default mappings for the web platform types declared in the TS lib.
/// Anything in this list resolves to its `web_sys::` equivalent unless the
/// user provides an explicit `--external` override (which wins via
/// `add_mapping` overwriting the entry).
pub const WEB_SYS_DEFAULTS: &[(&str, &str)] = &[
    ("AbortController", "::web_sys::AbortController"),
    ("AbortSignal", "::web_sys::AbortSignal"),
    ("Blob", "::web_sys::Blob"),
    ("Crypto", "::web_sys::Crypto"),
    ("CryptoKey", "::web_sys::CryptoKey"),
    ("DOMException", "::web_sys::DomException"),
    ("Event", "::web_sys::Event"),
    ("EventTarget", "::web_sys::EventTarget"),
    ("File", "::web_sys::File"),
    ("FormData", "::web_sys::FormData"),
    ("Headers", "::web_sys::Headers"),
    ("ReadableStream", "::web_sys::ReadableStream"),
    ("Request", "::web_sys::Request"),
    ("Response", "::web_sys::Response"),
    ("SubtleCrypto", "::web_sys::SubtleCrypto"),
    ("TextDecoder", "::web_sys::TextDecoder"),
    ("TextEncoder", "::web_sys::TextEncoder"),
    ("TransformStream", "::web_sys::TransformStream"),
    ("URL", "::web_sys::Url"),
    ("URLSearchParams", "::web_sys::UrlSearchParams"),
    ("WebSocket", "::web_sys::WebSocket"),
    ("Worker", "::web_sys::Worker"),
    ("WritableStream", "::web_sys::WritableStream"),
];

impl ExternalMap {
    pub fn new() -> Self {
        let mut map = Self::default();
        for &(name, path) in WEB_SYS_DEFAULTS.iter().chain(JS_SYS_RENAMES) {
            map.default_type_map
                .insert(name.to_string(), path.to_string());
        }
        for name in JS_SYS_INTL {
            map.default_type_map
                .insert(format!("Intl.{name}"), format!("::js_sys::Intl::{name}"));
        }
        map
    }

    /// Construct a map with no defaults — for tests that need to verify
    /// the user-added precedence in isolation.
    pub fn empty_for_test() -> Self {
        Self::default()
    }

    /// Drop the built-in web platform defaults. Used by the
    /// `--no-web-sys` CLI flag for environments that don't link
    /// `web_sys` (Node-only runtimes, custom JS hosts, …). The `js_sys`
    /// renames and `Intl` types stay: they need nothing beyond js-sys.
    pub fn clear_defaults(&mut self) {
        for &(name, _) in WEB_SYS_DEFAULTS {
            self.default_type_map.remove(name);
        }
    }

    /// Parse a CLI external mapping string.
    ///
    /// Format: `"LHS=RHS"` where:
    /// - `"Blob=::web_sys::Blob"` → explicit type map
    /// - `"node:buffer=node_buffer_sys"` → module map
    /// - `"node:*=node_sys::*"` → wildcard module map
    /// - `"Intl.Locale=my_intl::Locale"` → explicit type map, by qualified path
    /// - `"Intl.*=my_intl::*"` → wildcard namespace map
    /// - `"Fetcher<T>=::worker::Fetcher"` → explicit type map of a generic
    ///   Rust type, which keeps the type arguments a reference writes
    pub fn add_mapping(&mut self, mapping: &str) {
        let Some((lhs, rhs)) = mapping.split_once('=') else {
            return;
        };
        let lhs = lhs.trim();
        let rhs = rhs.trim();

        let is_module = |lhs: &str| lhs.contains(':') || lhs.contains('/');
        if lhs.ends_with('*') && rhs.ends_with('*') {
            let prefix = lhs.trim_end_matches('*');
            let rust_prefix = rhs.trim_end_matches('*').trim_end_matches("::");
            // A namespace path ("Intl.*") or a module prefix ("node:*").
            let wildcards = if prefix.ends_with('.') && !is_module(prefix) {
                &mut self.namespace_wildcard_map
            } else {
                &mut self.wildcard_map
            };
            wildcards.push((prefix.to_string(), rust_prefix.to_string()));
            // Sort by prefix length descending so longer (more specific) prefixes match first
            wildcards.sort_by_key(|b| std::cmp::Reverse(b.0.len()));
        } else if is_module(lhs) {
            // Module mapping: "node:buffer=node_buffer_sys"
            self.module_map.insert(lhs.to_string(), rhs.to_string());
        } else if let Some((name, _)) = lhs.split_once('<').filter(|_| lhs.ends_with('>')) {
            // Explicit generic type: "Fetcher<T>=::worker::Fetcher"
            let name = name.trim();
            self.generic_types.insert(name.to_string());
            self.type_map.insert(name.to_string(), rhs.to_string());
        } else {
            // Explicit type: "Blob=::web_sys::Blob"
            self.generic_types.remove(lhs);
            self.type_map.insert(lhs.to_string(), rhs.to_string());
        }
    }

    /// Parse multiple mappings from a comma-separated string.
    ///
    /// A comma inside `<…>` separates a generic mapping's parameters, not
    /// two mappings: `"Map<K, V>=::x::Map,Blob=my::Blob"` is two mappings.
    pub fn add_mappings(&mut self, mappings: &str) {
        let mut depth = 0usize;
        let mut start = 0;
        let mut add = |mapping: &str| {
            let mapping = mapping.trim();
            if !mapping.is_empty() {
                self.add_mapping(mapping);
            }
        };
        for (i, c) in mappings.char_indices() {
            match c {
                '<' => depth += 1,
                '>' => depth = depth.saturating_sub(1),
                ',' if depth == 0 => {
                    add(&mappings[start..i]);
                    start = i + 1;
                }
                _ => {}
            }
        }
        add(&mappings[start..]);
    }

    /// Resolve a type name imported from a module to a Rust path. `rust`
    /// is the name the module's bindings declare it under, which a
    /// mapping of the module names it by.
    ///
    /// Returns `None` if no mapping exists (caller should fall back to JsValue).
    pub fn resolve(&self, type_name: &str, rust: &str, from_module: &str) -> Option<RustPath> {
        // 1. User-supplied explicit type map (highest priority)
        if let Some(rust_path) = self.type_map.get(type_name) {
            return Some(RustPath {
                path: rust_path.clone(),
            });
        }

        // 2. and 3. The module's own mapping, then a wildcard's
        if let Some(path) = self.resolve_in_module(rust, from_module) {
            return Some(path);
        }

        // 4. Built-in default (web_sys) — last resort.
        self.default_type_map
            .get(type_name)
            .map(|rust_path| RustPath {
                path: rust_path.clone(),
            })
    }

    /// Resolve a name by the mappings of the module that exports it
    /// alone: the module's own, then the longest wildcard prefix's. No
    /// mapping of a type name applies, nor a default, which are of the
    /// globals. The path is the one the module's bindings have: `rust`,
    /// the Rust name they declare the type under, in the Rust module of
    /// the rest of the specifier (`node:fs/promises` under `node:*` is
    /// `fs::promises`).
    pub fn resolve_in_module(&self, rust: &str, from_module: &str) -> Option<RustPath> {
        if let Some(rust_crate) = self.module_map.get(from_module) {
            return Some(RustPath {
                path: format!("{rust_crate}::{rust}"),
            });
        }
        let (prefix, rust_crate) = self
            .wildcard_map
            .iter()
            .find(|(prefix, _)| from_module.starts_with(prefix))?;
        let rust_module = module_path(&from_module[prefix.len()..]).join("::");
        Some(RustPath {
            path: match rust_module.is_empty() {
                true => format!("{rust_crate}::{rust}"),
                false => format!("{rust_crate}::{rust_module}::{rust}"),
            },
        })
    }

    /// Whether a mapping covers `from_module`, whose bindings then name
    /// its types by their Rust names. One of them mapped by its own name
    /// is still a name of the module's, which numbers the others.
    pub fn names_in_module(&self, from_module: &str) -> bool {
        let covers = |(prefix, _): &(String, String)| from_module.starts_with(prefix.as_str());
        self.module_map.contains_key(from_module) || self.wildcard_map.iter().any(covers)
    }

    /// Whether a wildcard mapping covers the namespace of the qualified
    /// `path`, whose bindings then name its types by their Rust names,
    /// one mapped by its own path among them.
    pub fn names_in_namespace(&self, path: &str) -> bool {
        let covers = |(prefix, _): &(String, String)| path.starts_with(prefix.as_str());
        self.namespace_wildcard_map.iter().any(covers)
    }

    /// Whether `type_name` is mapped explicitly to a generic Rust type, one
    /// whose reference keeps its type arguments.
    pub fn is_generic(&self, type_name: &str) -> bool {
        self.generic_types.contains(type_name)
    }

    /// Resolve a type name without a known module (explicit type map only).
    pub fn resolve_type(&self, type_name: &str) -> Option<RustPath> {
        self.type_map
            .get(type_name)
            .or_else(|| self.default_type_map.get(type_name))
            .map(|rust_path| RustPath {
                path: rust_path.clone(),
            })
    }

    /// Resolve a qualified type path (`Intl.Locale`) that names no
    /// declaration: an explicit mapping of the path, then the longest
    /// wildcard namespace mapping covering it, then the built-in
    /// defaults. A wildcard's path is the one the namespace's bindings
    /// have, each namespace a module and the type under `rust`, its Rust
    /// name: `Intl.*=my_intl::*` maps `Intl.Locale` to `my_intl::Locale`
    /// and a nested `Intl.A.DOMFormat` to `my_intl::a::DomFormat`.
    pub fn resolve_qualified(&self, path: &str, rust: &str) -> Option<RustPath> {
        if let Some(rust_path) = self.type_map.get(path) {
            return Some(RustPath {
                path: rust_path.clone(),
            });
        }
        for (prefix, rust_prefix) in &self.namespace_wildcard_map {
            if let Some(rest) = path.strip_prefix(prefix.as_str()) {
                let mut inner: Vec<&str> = rest.split('.').collect();
                inner.pop();
                let mods = inner.iter().map(|ns| rustify(Kind::Value, ns) + "::");
                let mods: String = mods.collect();
                return Some(RustPath {
                    path: format!("{rust_prefix}::{mods}{rust}"),
                });
            }
        }
        self.default_type_map.get(path).map(|rust_path| RustPath {
            path: rust_path.clone(),
        })
    }

    /// Check if any mappings have been configured.
    pub fn is_empty(&self) -> bool {
        self.type_map.is_empty()
            && self.module_map.is_empty()
            && self.wildcard_map.is_empty()
            && self.namespace_wildcard_map.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_explicit_type_mapping() {
        let mut map = ExternalMap::new();
        map.add_mapping("Blob=::web_sys::Blob");

        let result = map.resolve("Blob", "Blob", "node:buffer");
        assert_eq!(result.unwrap().path, "::web_sys::Blob");

        // Unknown type returns None
        assert!(map.resolve("Unknown", "Unknown", "node:buffer").is_none());
    }

    #[test]
    fn a_type_mapped_with_parameters_is_generic() {
        let mut map = ExternalMap::new();
        map.add_mapping("Fetcher<T>=::worker::Fetcher");
        map.add_mapping("Plain=::worker::Plain");

        assert_eq!(
            map.resolve_type("Fetcher").unwrap().path,
            "::worker::Fetcher"
        );
        assert!(map.is_generic("Fetcher"));
        assert!(!map.is_generic("Plain"));

        // A later mapping by name alone replaces it, parameters and all.
        map.add_mapping("Fetcher=::other::Fetcher");
        assert!(!map.is_generic("Fetcher"));
    }

    #[test]
    fn a_comma_between_parameters_does_not_split_a_mapping() {
        let mut map = ExternalMap::new();
        map.add_mappings("Map<K, V>=::x::Map, Blob=my::Blob,Pair<A,B<C,D>>=::x::Pair");

        assert_eq!(map.resolve_type("Map").unwrap().path, "::x::Map");
        assert!(map.is_generic("Map"));
        assert_eq!(map.resolve_type("Blob").unwrap().path, "my::Blob");
        assert!(!map.is_generic("Blob"));
        assert_eq!(map.resolve_type("Pair").unwrap().path, "::x::Pair");
        assert!(map.is_generic("Pair"));
        assert!(map.resolve_type("V>").is_none());
        assert!(map.resolve_type("Map<K").is_none());
    }

    #[test]
    fn a_qualified_type_mapped_with_parameters_is_generic() {
        let mut map = ExternalMap::new();
        map.add_mapping("Intl.Foo<T>=::my_intl::Foo");

        assert_eq!(
            map.resolve_qualified("Intl.Foo", "Foo").unwrap().path,
            "::my_intl::Foo"
        );
        assert!(map.is_generic("Intl.Foo"));
    }

    #[test]
    fn test_module_mapping() {
        let mut map = ExternalMap::new();
        map.add_mapping("node:buffer=node_buffer_sys");

        let result = map.resolve("Blob", "Blob", "node:buffer");
        assert_eq!(result.unwrap().path, "node_buffer_sys::Blob");

        // Different module not mapped
        assert!(map.resolve("Foo", "Foo", "node:http").is_none());
    }

    #[test]
    fn test_wildcard_mapping() {
        let mut map = ExternalMap::new();
        map.add_mapping("node:*=node_sys::*");

        let result = map.resolve("Blob", "Blob", "node:buffer");
        assert_eq!(result.unwrap().path, "node_sys::buffer::Blob");

        let result2 = map.resolve("Server", "Server", "node:http");
        assert_eq!(result2.unwrap().path, "node_sys::http::Server");
    }

    #[test]
    fn a_modules_name_resolves_by_the_mappings_of_the_module_alone() {
        let mut map = ExternalMap::new();
        map.add_mappings("node:*=node_sys::*,x:foo=crate::ext,Blob=my::Blob");
        let of = |module: &str| map.resolve_in_module("Blob", module).map(|p| p.path);
        assert_eq!(of("x:foo").as_deref(), Some("crate::ext::Blob"));
        assert_eq!(of("node:buffer").as_deref(), Some("node_sys::buffer::Blob"));
        assert_eq!(of("node:").as_deref(), Some("node_sys::Blob"));
        assert_eq!(
            of("node:fs-extra/v2").as_deref(),
            Some("node_sys::fs_extra::v2::Blob")
        );
        // No mapping of the type's name, and no default.
        assert_eq!(of("other"), None);
        assert_eq!(map.resolve_in_module("Headers", "other"), None);
        assert_eq!(
            map.resolve("Blob", "Blob", "other").unwrap().path,
            "my::Blob"
        );
        assert_eq!(
            map.resolve("Blob", "Blob", "x:foo").unwrap().path,
            "my::Blob"
        );
        assert_eq!(
            map.resolve("Headers", "Headers", "other").unwrap().path,
            "::web_sys::Headers"
        );
    }

    #[test]
    fn test_explicit_overrides_wildcard() {
        let mut map = ExternalMap::new();
        map.add_mapping("node:*=node_sys::*");
        map.add_mapping("Blob=::web_sys::Blob");

        // Explicit wins
        let result = map.resolve("Blob", "Blob", "node:buffer");
        assert_eq!(result.unwrap().path, "::web_sys::Blob");

        // Wildcard for non-explicit types
        let result2 = map.resolve("Buffer", "Buffer", "node:buffer");
        assert_eq!(result2.unwrap().path, "node_sys::buffer::Buffer");
    }

    #[test]
    fn test_comma_separated() {
        let mut map = ExternalMap::new();
        map.add_mappings("Blob=::web_sys::Blob, node:*=node_sys::*");

        assert_eq!(
            map.resolve("Blob", "Blob", "node:buffer").unwrap().path,
            "::web_sys::Blob"
        );
        assert_eq!(
            map.resolve("Server", "Server", "node:http").unwrap().path,
            "node_sys::http::Server"
        );
    }

    #[test]
    fn test_web_sys_default_resolves_known_types() {
        let map = ExternalMap::new();
        assert_eq!(
            map.resolve("Blob", "Blob", "irrelevant").unwrap().path,
            "::web_sys::Blob"
        );
        assert_eq!(
            map.resolve_type("Headers").unwrap().path,
            "::web_sys::Headers"
        );
        assert!(map.resolve_type("NotABuiltin").is_none());
    }

    #[test]
    fn test_user_explicit_overrides_default() {
        let mut map = ExternalMap::new();
        map.add_mapping("Blob=my_crate::CustomBlob");
        assert_eq!(
            map.resolve("Blob", "Blob", "any").unwrap().path,
            "my_crate::CustomBlob"
        );
    }

    #[test]
    fn test_user_module_map_overrides_default() {
        // A user mapping `node:buffer=node_buffer_sys` should win over
        // the web_sys default for `Blob`, since the user clearly meant
        // to source `Blob` from `node:buffer`.
        let mut map = ExternalMap::new();
        map.add_mapping("node:buffer=node_buffer_sys");
        assert_eq!(
            map.resolve("Blob", "Blob", "node:buffer").unwrap().path,
            "node_buffer_sys::Blob"
        );
    }

    #[test]
    fn test_clear_defaults_disables_web_sys() {
        let mut map = ExternalMap::new();
        map.clear_defaults();
        assert!(map.resolve("Blob", "Blob", "any").is_none());
        assert!(map.resolve_type("Headers").is_none());
        assert_eq!(
            map.resolve_type("URIError").unwrap().path,
            "::js_sys::UriError"
        );
        assert_eq!(
            map.resolve_qualified("Intl.Locale", "Locale").unwrap().path,
            "::js_sys::Intl::Locale"
        );
    }

    #[test]
    fn test_qualified_defaults_and_overrides() {
        let mut map = ExternalMap::new();
        assert_eq!(
            map.resolve_qualified("Intl.DateTimeFormatOptions", "DateTimeFormatOptions")
                .unwrap()
                .path,
            "::js_sys::Intl::DateTimeFormatOptions"
        );
        // Only the qualified path maps: a bare `Locale` is another name.
        assert!(map.resolve_type("Locale").is_none());
        assert!(map.resolve_qualified("Intl.Missing", "Missing").is_none());

        map.add_mapping("Intl.DateTimeFormatOptions=my::Opts");
        assert_eq!(
            map.resolve_qualified("Intl.DateTimeFormatOptions", "DateTimeFormatOptions")
                .unwrap()
                .path,
            "my::Opts"
        );
        assert_eq!(
            map.resolve_qualified("Intl.Locale", "Locale").unwrap().path,
            "::js_sys::Intl::Locale"
        );
    }

    #[test]
    fn test_namespace_wildcard() {
        let mut map = ExternalMap::new();
        map.add_mapping("Intl.*=my_intl::*");
        map.add_mapping("Intl.Locale=my::Locale");
        // Explicit beats the wildcard, which beats the defaults.
        assert_eq!(
            map.resolve_qualified("Intl.Locale", "Locale").unwrap().path,
            "my::Locale"
        );
        assert_eq!(
            map.resolve_qualified("Intl.DateTimeFormatOptions", "DateTimeFormatOptions")
                .unwrap()
                .path,
            "my_intl::DateTimeFormatOptions"
        );
        assert_eq!(
            map.resolve_qualified("Intl.A.DOMFormat", "DomFormat")
                .unwrap()
                .path,
            "my_intl::a::DomFormat"
        );
        assert!(map.resolve_qualified("Other.Locale", "Locale").is_none());
        // A namespace wildcard isn't a module prefix.
        assert!(map.resolve("Locale", "Locale", "Intl.x").is_none());
    }

    #[test]
    fn test_subpath_wildcard() {
        let mut map = ExternalMap::new();
        map.add_mapping("node:*=node_sys::*");

        let result = map.resolve("ReadableStream", "ReadableStream", "node:stream/web");
        assert_eq!(
            result.unwrap().path,
            "node_sys::stream::web::ReadableStream"
        );
    }
}
