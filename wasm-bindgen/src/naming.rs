//! JS name → Rust name conversion utilities.

use std::collections::HashSet;

use heck::{ToShoutySnakeCase, ToSnakeCase, ToUpperCamelCase};

/// What a name of the IR names in Rust, which is how it is cased.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// A class, interface, dictionary, enum, alias or type parameter,
    /// and a trait or marker made from one.
    Type,
    /// A variant of an enum.
    Arm,
    /// A function, method, accessor, static, parameter or module.
    Value,
    /// A constant member, a `pub const`.
    Const,
}

/// The Rust name of `name`, a name of the IR or one made from its
/// names, as a `kind`: a type and an arm in `UpperCamelCase`, a value
/// in `snake_case` and a constant in `UPPER_SNAKE_CASE`, each as web-sys
/// cases it. An arm of a number literal is the number, which
/// [`crate::names::ident`] spells. No Rust identifier is cased any other
/// way; `ident` escapes what this returns where it is emitted, after a
/// prefix, a suffix or a number is added.
pub fn rustify(kind: Kind, name: &str) -> String {
    match kind {
        Kind::Arm if ts_gen_abi::text::is_number(name) => name.to_string(),
        Kind::Type | Kind::Arm => upper_camel(name),
        Kind::Value => snake(name),
        Kind::Const => upper_snake(name),
    }
}

/// A JS name with the words web-sys sets apart before casing: `HTML`
/// ends a word, and `1D`, `2D` and `3D` are words of their own, so
/// `HTMLHRElement` is `HtmlHrElement` and `scale3D` `scale_3d`. A `D`
/// before a lowercase letter starts the word after the digit, which no
/// name of WebIDL has: `D1Database` is `D1` and `Database`.
fn fixed(name: &str) -> String {
    let name = name.replace("HTML", "HTML_");
    let mut out = String::with_capacity(name.len() + 2);
    let mut chars = name.chars().peekable();
    while let Some(c) = chars.next() {
        let mut after = chars.clone();
        let dimension = matches!(c, '1' | '2' | '3')
            && after.next() == Some('D')
            && !after.next().is_some_and(char::is_lowercase);
        match dimension {
            true => {
                chars.next();
                out.extend(['_', c, 'd']);
            }
            false => out.push(c),
        }
    }
    out
}

/// Rust module path for a JS module specifier, one snake_case segment per
/// `:` or `/` component: `node:fs/promises` → `node::fs::promises`.
/// Components without an identifier character, such as the `*` of
/// `assets:*`, are dropped.
pub fn module_path(specifier: &str) -> Vec<String> {
    specifier
        .split([':', '/'])
        .map(|component| {
            let component: String = component
                .chars()
                .filter(|c| c.is_alphanumeric() || matches!(c, '_' | '-'))
                .collect();
            rustify(Kind::Value, &component)
        })
        .filter(|segment| !segment.is_empty())
        .collect()
}

/// A JS name as the Rust name of a function, method, accessor, static or
/// parameter: its `snake_case` as web-sys cases it, which is heck's of
/// the name [`fixed`]. A run of capitals is one word and a digit splits
/// none, so `getElementById` is `get_element_by_id`, `toISOString`
/// `to_iso_string` and `Float32Array` `float32_array`.
///
/// Keywords are not escaped: `ident` does that where a name is emitted,
/// after a prefix like `try_` or `set_` and a suffix like `_with_foo`
/// are composed.
fn snake(name: &str) -> String {
    match symbol_words(name) {
        Some(words) => words.join("_"),
        None => fixed(name).to_snake_case(),
    }
}

/// A JS name as the Rust name of a constant: its `UPPER_SNAKE_CASE` as
/// web-sys cases it, which is heck's of the name [`fixed`], the words of
/// [`snake`] in upper case. A name WebIDL writes that way is itself
/// (`TEXTURE_2D`, `UNSIGNED_SHORT_5_6_5`, `LOG10E`), and `FLOAT_MAT2x3` is
/// `FLOAT_MAT2X3`.
fn upper_snake(name: &str) -> String {
    match symbol_words(name) {
        Some(words) => words.join("_").to_uppercase(),
        None => fixed(name).to_shouty_snake_case(),
    }
}

/// The Rust identifier a JS name binds under: its `snake_case` form with
/// the characters a Rust identifier can't hold separating its words
/// (`$data` → `data`, `@cf/model` → `cf_model`). Keywords and a leading
/// digit are left to `make_ident`, after prefixes like `set_` are composed.
pub fn snake_ident(js_name: &str) -> String {
    ident_chars(&rustify(Kind::Value, js_name))
}

/// The `snake_case` name part a string literal gives a binding: its words,
/// which the characters an identifier can't hold separate (`text/plain` →
/// `text_plain`). A literal without any is its symbols spelled out (`*` →
/// `star`), or `empty`.
pub fn literal_snake(literal: &str) -> String {
    let words: Vec<&str> = literal
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .collect();
    if words.is_empty() {
        return symbol_words(literal).map_or_else(|| "empty".to_string(), |w| w.join("_"));
    }
    rustify(Kind::Value, &words.join("_"))
}

/// The characters of `name` a Rust identifier can hold.
pub fn ident_chars(name: &str) -> String {
    name.chars()
        .filter(|c| c.is_alphanumeric() || *c == '_')
        .collect()
}

/// The order in which JS names claim the Rust name they convert to: a name
/// spelled the same in Rust (`ajax`, `foo_bar`) first, then one that only
/// changes case (`fooBar`), then one that loses or spells out characters
/// (`$ajax`, `[Symbol.iterator]`). The binding whose JS name reads as the
/// Rust name keeps it, whatever the declaration order.
pub fn naming_priority(js_name: &str, rust_name: &str) -> u8 {
    if js_name == rust_name {
        0
    } else if js_name.chars().any(char::is_alphanumeric)
        && js_name.chars().all(|c| c.is_alphanumeric() || c == '_')
    {
        1
    } else {
        2
    }
}

/// A JS name as the Rust name of a type: its `UpperCamelCase` as web-sys
/// cases it, which is heck's of the name [`fixed`]. A run of capitals is
/// one word and underscores are dropped, so `DOMTokenList` is
/// `DomTokenList`, `WebGL2RenderingContext` `WebGl2RenderingContext` and
/// `WEBGL_draw_buffers` `WebglDrawBuffers`.
fn upper_camel(name: &str) -> String {
    match symbol_words(name) {
        Some(words) => words.join("_").to_upper_camel_case(),
        None => fixed(name).to_upper_camel_case(),
    }
}

/// Spell out the symbols of a name with no alphanumeric characters, which
/// would otherwise sanitise to nothing: `$$` → `["dollar", "dollar"]`, so
/// `$` and `$$` get usable, distinct names.
pub fn symbol_words(name: &str) -> Option<Vec<&'static str>> {
    if name.chars().any(char::is_alphanumeric) {
        return None;
    }
    let words: Vec<_> = name.chars().filter_map(symbol_word).collect();
    (!words.is_empty()).then_some(words)
}

fn symbol_word(c: char) -> Option<&'static str> {
    Some(match c {
        '$' => "dollar",
        '_' => "underscore",
        '@' => "at",
        '#' => "hash",
        '%' => "percent",
        '&' => "amp",
        '*' => "star",
        '+' => "plus",
        '-' => "minus",
        '.' => "dot",
        '/' => "slash",
        ':' => "colon",
        '<' => "lt",
        '=' => "eq",
        '>' => "gt",
        '?' => "question",
        '!' => "bang",
        '^' => "caret",
        '|' => "pipe",
        '~' => "tilde",
        _ => return None,
    })
}

/// snake_case identifier fragment for a number literal: `1`, `0_5`, `neg_1`.
pub fn number_literal_snake(n: f64) -> String {
    let abs = n.abs().to_string().replace('.', "_");
    if n < 0.0 {
        format!("neg_{abs}")
    } else {
        abs
    }
}

/// How a claimed name is respelled when its candidate is taken.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Suffix {
    /// `Foo_`, `Foo_2`, …: a declared type moved aside from a prelude
    /// name, re-exported under its own name.
    Trailing,
    /// `foo_2`, `foo_3`, …: a further binding sharing a snake_case ident.
    Snake,
    /// `Foo2`, `Foo3`, …: a further synthesised PascalCase type.
    Pascal,
    /// `a2`, `a3`, …: a further parameter. wasm-bindgen splits each
    /// parameter `a` into `a_1` … `a_4` in the code it generates.
    Param,
}

/// The names claimed in one Rust scope.
///
/// Every identifier ts-gen invents, whether a type moved aside from the
/// `js_sys` glob, an overload or `try_` sibling inside an extern block, a
/// synthesised interface or dynamic-union enum, an enum variant or a
/// static, resolves collisions the same way: the first free candidate
/// against the scope's claimed set. Only the fallback spelling depends on
/// what kind of name is being claimed, which is the [`Suffix`].
#[derive(Debug, Default, Clone)]
pub struct LocalScope {
    claimed: HashSet<String>,
    reserved: HashSet<String>,
}

impl LocalScope {
    /// Claim `name` exactly as spelled. Returns whether it was free.
    pub fn claim(&mut self, name: impl Into<String>) -> bool {
        self.claimed.insert(name.into())
    }

    /// Whether `name` is claimed.
    pub fn claimed(&self, name: &str) -> bool {
        self.claimed.contains(name)
    }

    /// Claim `name` for a declaration emitted later, which frees it again
    /// with [`Self::unreserve`] just before declaring it. Until then no
    /// other name, a derived `try_` one included, can take it.
    pub fn reserve(&mut self, name: impl Into<String>) {
        let name = name.into();
        self.claimed.insert(name.clone());
        self.reserved.insert(name);
    }

    /// Free a [`Self::reserve`]d name for its declaration to claim. Only the
    /// first call frees it, so a repeated declaration is still numbered.
    pub fn unreserve(&mut self, name: &str) {
        if self.reserved.remove(name) {
            self.claimed.remove(name);
        }
    }

    /// Claim `candidate`, or the first free respelling of it under
    /// `suffix`, and return the name claimed.
    pub fn declare(&mut self, candidate: &str, suffix: Suffix) -> String {
        if self.claim(candidate) {
            return candidate.to_string();
        }
        if suffix == Suffix::Trailing {
            let trailing = format!("{candidate}_");
            if self.claim(trailing.clone()) {
                return trailing;
            }
        }
        for n in 2u32.. {
            let name = match suffix {
                Suffix::Trailing | Suffix::Snake => format!("{candidate}_{n}"),
                Suffix::Pascal | Suffix::Param => format!("{candidate}{n}"),
            };
            if self.claim(name.clone()) {
                return name;
            }
        }
        unreachable!("every scope has a free numbered name")
    }
}

/// The Rust name of the binding `local` exported as `public`. A default
/// export has no name of its own, so it keeps the local one.
pub fn rust_name<'n>(local: &'n str, public: &'n str) -> &'n str {
    if public == "default" {
        local
    } else {
        public
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `1D`, `2D` and `3D` are words of their own where WebIDL has them,
    /// at the end of a word: before a lowercase letter the `D` starts
    /// the next word.
    #[test]
    fn a_dimension_is_a_word_at_the_end_of_one_alone() {
        for (name, ty, value) in [
            ("D1Database", "D1Database", "d1_database"),
            (
                "D1DatabaseSession",
                "D1DatabaseSession",
                "d1_database_session",
            ),
            ("V1Deployment", "V1Deployment", "v1_deployment"),
            ("S3Destination", "S3Destination", "s3_destination"),
            ("getS3Data", "GetS3Data", "get_s3_data"),
            (
                "listV2Deployments",
                "ListV2Deployments",
                "list_v2_deployments",
            ),
            ("texImage2D", "TexImage2d", "tex_image_2d"),
            (
                "CanvasRenderingContext2D",
                "CanvasRenderingContext2d",
                "canvas_rendering_context_2d",
            ),
            (
                "MAX_3D_TEXTURE_SIZE",
                "Max3dTextureSize",
                "max_3d_texture_size",
            ),
            ("is2D", "Is2d", "is_2d"),
            ("Path2DInit", "Path2dInit", "path_2d_init"),
            ("TEXTURE_2D_ARRAY", "Texture2dArray", "texture_2d_array"),
        ] {
            assert_eq!(rustify(Kind::Type, name), ty);
            assert_eq!(rustify(Kind::Value, name), value);
        }
    }

    #[test]
    fn a_name_is_cased_by_its_kind() {
        for (name, ty, value) in [
            ("DOMTokenList", "DomTokenList", "dom_token_list"),
            ("texImage2D", "TexImage2d", "tex_image_2d"),
            ("PARAMS", "Params", "params"),
            ("_T", "T", "t"),
        ] {
            assert_eq!(rustify(Kind::Type, name), ty);
            assert_eq!(rustify(Kind::Arm, name), ty);
            assert_eq!(rustify(Kind::Value, name), value);
        }
        for (arm, rust) in [
            ("BGRA", "Bgra"),
            ("NoReferrer", "NoReferrer"),
            ("Empty", "Empty"),
            ("N1D", "N1d"),
            ("N2d", "N2d"),
            ("NegOne", "NegOne"),
            ("LtEq", "LtEq"),
            ("F64Array", "F64Array"),
        ] {
            assert_eq!(rustify(Kind::Arm, arm), rust);
        }
        // An arm of a number literal is the number.
        for number in ["404", "-1", "0.5"] {
            assert_eq!(rustify(Kind::Arm, number), number);
        }
    }

    #[test]
    fn local_scope_respells_by_suffix() {
        let mut scope = LocalScope::default();
        for name in ["Map", "Map_", "foo", "Kind", "Kind2"] {
            assert!(scope.claim(name));
        }
        assert_eq!(scope.declare("Set", Suffix::Trailing), "Set");
        assert_eq!(scope.declare("Map", Suffix::Trailing), "Map_2");
        assert_eq!(scope.declare("foo", Suffix::Snake), "foo_2");
        assert_eq!(scope.declare("foo", Suffix::Snake), "foo_3");
        assert_eq!(scope.declare("Kind", Suffix::Pascal), "Kind3");
        assert!(!scope.claim("Kind3"));
        assert!(!scope.claim("foo_3"));
    }

    #[test]
    fn module_path_splits_scheme_and_subpath() {
        let path = |spec: &str| module_path(spec).join("::");
        assert_eq!(path("node:fs"), "node::fs");
        assert_eq!(path("node:fs/promises"), "node::fs::promises");
        assert_eq!(path("cloudflare:email"), "cloudflare::email");
        assert_eq!(path("node:http2"), "node::http2");
        assert_eq!(path("es-module-lexer"), "es_module_lexer");
        assert_eq!(path("@scope/pkg/sub"), "scope::pkg::sub");
        assert_eq!(path("assets:*"), "assets");
        assert_eq!(path("worker_threads"), "worker_threads");
    }

    #[test]
    fn symbol_only_names_are_spelled_out() {
        assert_eq!(rustify(Kind::Value, "$"), "dollar");
        assert_eq!(rustify(Kind::Value, "$$"), "dollar_dollar");
        assert_eq!(rustify(Kind::Value, "_"), "underscore");
        assert_eq!(rustify(Kind::Value, "$foo"), "foo");
        assert_eq!(rustify(Kind::Type, "$_"), "DollarUnderscore");
        assert_eq!(rustify(Kind::Value, "☃"), "");
    }

    #[test]
    fn reserved_names_are_freed_once() {
        let mut scope = LocalScope::default();
        scope.reserve("data");
        assert_eq!(scope.declare("data", Suffix::Snake), "data_2");
        scope.unreserve("data");
        assert_eq!(scope.declare("data", Suffix::Snake), "data");
        scope.unreserve("data");
        assert_eq!(scope.declare("data", Suffix::Snake), "data_3");
    }

    #[test]
    fn naming_priority_prefers_names_spelled_as_in_rust() {
        assert_eq!(naming_priority("foo_bar", "foo_bar"), 0);
        assert_eq!(naming_priority("type", "type"), 0);
        assert_eq!(naming_priority("fooBar", "foo_bar"), 1);
        assert_eq!(naming_priority("_", "underscore"), 2);
        assert_eq!(naming_priority("$fooBar", "foo_bar"), 2);
        assert_eq!(naming_priority("[Symbol.iterator]", "iterator"), 2);
    }

    #[test]
    fn snake_ident_strips_invalid_characters() {
        assert_eq!(snake_ident("$data"), "data");
        assert_eq!(snake_ident("@cf/model"), "cf_model");
        assert_eq!(snake_ident("fooBar"), "foo_bar");
        assert_eq!(snake_ident("$$"), "dollar_dollar");
    }

    /// A constant is the words of its snake case in upper case, so a
    /// name WebIDL writes in upper case is itself.
    #[test]
    fn a_constant_is_cased_as_web_sys_cases_it() {
        for js in [
            "ELEMENT_NODE",
            "TEXTURE_2D",
            "TEXTURE_2D_ARRAY",
            "MAX_3D_TEXTURE_SIZE",
            "UNSIGNED_SHORT_5_6_5",
            "UNSIGNED_INT_24_8",
            "DEPTH24_STENCIL8",
            "RGB5_A1",
            "LOG10E",
            "SQRT1_2",
            "E",
            "値",
        ] {
            assert_eq!(rustify(Kind::Const, js), js);
        }
        for (js, rust) in [
            ("FLOAT_MAT2x3", "FLOAT_MAT2X3"),
            (
                "COMPRESSED_RGBA_ASTC_4x4_KHR",
                "COMPRESSED_RGBA_ASTC_4X4_KHR",
            ),
            ("e", "E"),
            ("maxValue", "MAX_VALUE"),
            ("max_value", "MAX_VALUE"),
            ("MaxValue", "MAX_VALUE"),
            ("Max_VALUE", "MAX_VALUE"),
            ("__PRIVATE", "PRIVATE"),
            ("Float32Array", "FLOAT32_ARRAY"),
            ("Texture2d", "TEXTURE2D"),
            ("texImage2D", "TEX_IMAGE_2D"),
            ("2D", "2D"),
            ("TEXTURE2D", "TEXTURE_2D"),
            ("HTMLFoo", "HTML_FOO"),
            ("innerHTML", "INNER_HTML"),
            ("HTMLELEMENT", "HTML_ELEMENT"),
            ("D1Database", "D1_DATABASE"),
            ("max-value", "MAX_VALUE"),
            ("$max", "MAX"),
            ("text/plain", "TEXT_PLAIN"),
            ("$", "DOLLAR"),
            ("_", "UNDERSCORE"),
            ("déjàVu", "DÉJÀ_VU"),
        ] {
            assert_eq!(rustify(Kind::Const, js), rust, "{js}");
        }
        for js in ["maxValue", "TEXTURE_2D", "HTMLFoo", "$", "text/plain"] {
            let value = rustify(Kind::Value, js);
            assert_eq!(rustify(Kind::Const, js), value.to_uppercase());
        }
    }

    #[test]
    fn test_snake_case() {
        assert_eq!(rustify(Kind::Value, "getUserById"), "get_user_by_id");
        assert_eq!(rustify(Kind::Value, "HTMLElement"), "html_element");
        assert_eq!(rustify(Kind::Value, "send"), "send");
    }

    #[test]
    fn a_member_is_cased_as_web_sys_cases_it() {
        for (js, rust) in [
            ("scale3d", "scale3d"),
            ("uniform1f", "uniform1f"),
            ("uniformMatrix2x3fv", "uniform_matrix2x3fv"),
            ("texImage2D", "tex_image_2d"),
            ("is2D", "is_2d"),
            ("m11", "m11"),
            ("UNSIGNED_INT_24_8", "unsigned_int_24_8"),
        ] {
            assert_eq!(rustify(Kind::Value, js), rust);
        }
        let dimension = rustify(Kind::Value, "maxTextureDimension2D");
        assert_eq!(dimension, "max_texture_dimension_2d");
        assert_eq!(rustify(Kind::Value, "getElementById"), "get_element_by_id");
        assert_eq!(rustify(Kind::Value, "innerHTML"), "inner_html");
        assert_eq!(rustify(Kind::Value, "toISOString"), "to_iso_string");
        assert_eq!(rustify(Kind::Value, "getV8Info"), "get_v8_info");
        assert_eq!(rustify(Kind::Value, "INDEX_SIZE_ERR"), "index_size_err");
    }

    #[test]
    fn a_type_is_cased_as_web_sys_cases_it() {
        for (js, rust) in [
            ("URL", "Url"),
            ("DOMException", "DomException"),
            ("XMLHttpRequest", "XmlHttpRequest"),
            ("HTMLHRElement", "HtmlHrElement"),
            ("SVGGElement", "SvggElement"),
            ("WebGL2RenderingContext", "WebGl2RenderingContext"),
            ("CanvasRenderingContext2D", "CanvasRenderingContext2d"),
            ("WEBGL_draw_buffers", "WebglDrawBuffers"),
            ("Element", "Element"),
            ("Float32Array", "Float32Array"),
            ("_Foo", "Foo"),
            ("$", "Dollar"),
        ] {
            assert_eq!(rustify(Kind::Type, js), rust);
        }
    }

    #[test]
    fn a_digit_splits_no_word() {
        assert_eq!(rustify(Kind::Value, "Float32Array"), "float32_array");
        assert_eq!(rustify(Kind::Value, "Int8Array"), "int8_array");
        assert_eq!(
            rustify(Kind::Value, "Uint8ClampedArray"),
            "uint8_clamped_array"
        );
        assert_eq!(rustify(Kind::Value, "BigInt64Array"), "big_int64_array");
        assert_eq!(rustify(Kind::Value, "Float64"), "float64");
    }

    #[test]
    fn test_literal_snake() {
        assert_eq!(literal_snake("arrayBuffer"), "array_buffer");
        assert_eq!(literal_snake("Set-Cookie"), "set_cookie");
        assert_eq!(literal_snake("utf-8"), rustify(Kind::Value, "utf-8"));
        assert_eq!(literal_snake("a/b"), "a_b");
        assert_eq!(literal_snake("a.b:c"), "a_b_c");
        assert_eq!(literal_snake("image/*"), "image");
        assert_eq!(literal_snake("9lives"), "9lives");
        assert_eq!(literal_snake(""), "empty");
        assert_eq!(literal_snake(" "), "empty");
        assert_eq!(literal_snake("*"), "star");
        assert_eq!(literal_snake("-"), "minus");
        assert_eq!(literal_snake(" / "), "slash");
        assert_eq!(literal_snake("*"), rustify(Kind::Value, "*"));
    }

    #[test]
    fn test_number_literal_names() {
        assert_eq!(number_literal_snake(1.0), "1");
        assert_eq!(number_literal_snake(0.5), "0_5");
        assert_eq!(number_literal_snake(-1.0), "neg_1");
    }

    #[test]
    fn test_snake_case_non_ascii() {
        assert_eq!(rustify(Kind::Value, "déjà"), "déjà");
        assert_eq!(rustify(Kind::Value, "voilàLà2"), "voilà_là2");
    }

    #[test]
    fn test_pascal_case() {
        assert_eq!(rustify(Kind::Type, "readableStream"), "ReadableStream");
        assert_eq!(rustify(Kind::Type, "my_type"), "MyType");
    }

    #[test]
    fn test_keywords_not_escaped() {
        // Keywords are NOT escaped by `rustify` — `ident` handles
        // them with r# at the codegen boundary, after name composition.
        assert_eq!(rustify(Kind::Value, "type"), "type");
        assert_eq!(rustify(Kind::Value, "match"), "match");
        assert_eq!(rustify(Kind::Value, "return"), "return");
        assert_eq!(rustify(Kind::Value, "raw"), "raw");
    }
}
