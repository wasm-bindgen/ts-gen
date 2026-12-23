//! The names the parse model makes: `snake_case` and PascalCase forms of
//! JS names, and names kept apart in one scope.

use std::collections::HashSet;

use convert_case::{Case, Casing};

/// Convert a JS identifier to `snake_case`.
///
/// Departs from `convert_case::Case::Snake` in one place: digits
/// don't introduce a word boundary when they trail an alphabetic
/// run. So `Float32Array` → `float32_array` (not `float_32_array`),
/// `Int8Array` → `int8_array`, `Uint8ClampedArray` →
/// `uint8_clamped_array`. This matches the historical wasm-bindgen /
/// `js_sys` naming convention for typed arrays and produces more
/// readable identifiers in general.
///
/// We keep the digit-as-boundary behavior in the *other* direction
/// — a digit followed by a letter still introduces a boundary
/// (`HTML5Element` → `html5_element` would still split the `5e`,
/// matching the standard convention).
pub fn to_snake_case(name: &str) -> String {
    if let Some(words) = symbol_words(name) {
        return words.join("_");
    }
    // First pass through `convert_case::Case::Snake` to do the
    // standard splits (camelCase boundaries, runs of caps, etc.).
    let standard = name.to_case(Case::Snake);

    // Then merge any `<word>_<digits>(_|$)` back into `<word><digits>`.
    // The trailing context (`_` or end) ensures we only merge digits
    // that originally trailed a letter run, not standalone numeric
    // segments.
    let chars: Vec<char> = standard.chars().collect();
    let mut out = String::with_capacity(standard.len());
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        // Look for `<letter>_<digits>` and elide the `_`.
        if c.is_alphabetic() && chars.get(i + 1) == Some(&'_') {
            let mut j = i + 2;
            while j < chars.len() && chars[j].is_ascii_digit() {
                j += 1;
            }
            // Only merge when the digit run is followed by a word
            // boundary (`_` or end) — otherwise it's a separate
            // numeric segment we want to keep separated.
            let merged_ok = j > i + 2 && (j == chars.len() || chars[j] == '_');
            if merged_ok {
                out.push(c);
                out.extend(&chars[i + 2..j]);
                i = j;
                continue;
            }
        }
        out.push(c);
        i += 1;
    }
    out
}

/// `name` as a part of a name that is made up (IR.md §4): its words in
/// upper camel case, as [`ts_gen_abi::naming::pascal`] reads them, and
/// the symbols of one that has none spelled out.
pub fn to_pascal_case(name: &str) -> String {
    match symbol_words(name) {
        Some(words) => words.into_iter().map(ts_gen_abi::naming::pascal).collect(),
        None => ts_gen_abi::naming::pascal(name),
    }
}

/// `<Owner><Part>`, the name made up for what `part` of `owner` holds:
/// each as [`to_pascal_case`] has it (`HTMLElement`, `Ai_Cf_Model` →
/// `AiCfModel`, `URL` → `Url`). An owner made up before is as it is,
/// having no separator, unless it is capitals alone, which read as the
/// one word they are to a generator (`A` and `B` as `AB`, then `Ab`).
pub(crate) fn owned(owner: &str, part: &str) -> String {
    to_pascal_case(owner) + &to_pascal_case(part)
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

/// The name of the arm of an enum for the string `s`, as a union's is
/// named ([`ts_gen_abi::naming::arm_name`]): `"text"` → `Text`,
/// `"NOT_FOUND"` → `NotFound`, `"BGRA"` → `BGRA`, `""` → `Empty`.
pub fn to_enum_variant(s: &str) -> String {
    use ts_gen_abi::ir::{Literal, Type};
    ts_gen_abi::naming::arm_name(&Type::Lit(Literal::Str(s.to_string())))
}

/// The PascalCase name part a spelling gives a type: its words, which the
/// characters an identifier can't hold separate (`text/plain` →
/// `TextPlain`, `{ ms?: number }` → `MsNumber`). A spelling without any is
/// its symbols spelled out (`*` → `Star`), or `Empty`.
pub(crate) fn spelling_pascal(spelling: &str) -> String {
    match to_pascal_case(spelling) {
        words if words.is_empty() => "Empty".to_string(),
        words => words,
    }
}

/// Deduplicate names in-place by appending `_2`, `_3`, etc. to collisions.
pub fn dedup_names(names: &mut [String]) {
    let mut scope = LocalScope::default();
    for name in names.iter_mut() {
        *name = scope.declare(name, Suffix::Snake);
    }
}

/// How a claimed name is respelled when its candidate is taken.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Suffix {
    /// `foo_2`, `foo_3`, …: a further name sharing a spelling.
    Snake,
    /// `Foo2`, `Foo3`, …: a further synthesised PascalCase type.
    Pascal,
}

/// The names claimed in one scope.
///
/// Every name the parse invents, a synthesised interface or enum or an
/// enum variant, resolves collisions the same way: the first free
/// candidate against the scope's claimed set. Only the fallback spelling
/// depends on what kind of name is being claimed, which is the [`Suffix`].
#[derive(Debug, Default, Clone)]
pub struct LocalScope {
    claimed: HashSet<String>,
}

impl LocalScope {
    /// A scope with `names` already claimed.
    pub fn with_claimed<I, S>(names: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        Self {
            claimed: names.into_iter().map(Into::into).collect(),
        }
    }

    pub fn contains(&self, name: &str) -> bool {
        self.claimed.contains(name)
    }

    /// Claim `name` exactly as spelled. Returns whether it was free.
    pub fn claim(&mut self, name: impl Into<String>) -> bool {
        self.claimed.insert(name.into())
    }

    /// Give a claimed name back, for a declaration that was named before
    /// it turned out not to be emitted.
    pub fn release(&mut self, name: &str) {
        self.claimed.remove(name);
    }

    /// Claim `candidate`, or the first free respelling of it under
    /// `suffix`, and return the name claimed.
    pub fn declare(&mut self, candidate: &str, suffix: Suffix) -> String {
        if self.claim(candidate) {
            return candidate.to_string();
        }
        for n in 2u32.. {
            let name = match suffix {
                Suffix::Snake => format!("{candidate}_{n}"),
                Suffix::Pascal => format!("{candidate}{n}"),
            };
            if self.claim(name.clone()) {
                return name;
            }
        }
        unreachable!("every scope has a free numbered name")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn local_scope_respells_by_suffix() {
        let mut scope = LocalScope::with_claimed(["foo", "Kind", "Kind2"]);
        assert_eq!(scope.declare("bar", Suffix::Snake), "bar");
        assert_eq!(scope.declare("foo", Suffix::Snake), "foo_2");
        assert_eq!(scope.declare("foo", Suffix::Snake), "foo_3");
        assert_eq!(scope.declare("Kind", Suffix::Pascal), "Kind3");
        assert!(scope.contains("Kind3"));
        assert!(!scope.claim("foo_3"));
    }

    #[test]
    fn an_owner_is_spelled_as_a_part() {
        assert_eq!(
            owned("Ai_Cf_Model_Messages_1", "messages"),
            "AiCfModelMessages1Messages"
        );
        assert_eq!(owned("HTMLElement", "tagName"), "HTMLElementTagName");
        assert_eq!(owned("URL", "searchParams"), "UrlSearchParams");
        assert_eq!(owned("$", "each"), "DollarEach");
        // A name made up before is an owner as it is.
        for (owner, part) in [
            ("Ai_Cf_Model", "messages"),
            ("HTMLElement", "tagName"),
            ("URL", "searchParams"),
            ("node", "ELEMENT_NODE"),
            ("Qwen3_30B", "A3B"),
        ] {
            let made = owned(owner, part);
            assert_eq!(to_pascal_case(&made), made, "{owner} {part}");
            assert_eq!(owned(&made, "x"), format!("{made}X"));
        }
        // But for one of capitals alone, the one word a generator reads.
        assert_eq!(owned("A_B", "C"), "ABC");
        assert_eq!(owned("ABC", "d"), "AbcD");
    }

    #[test]
    fn dedup_names_never_lands_on_a_later_name() {
        let mut names: Vec<String> = ["A", "A", "A_2"].map(String::from).into();
        dedup_names(&mut names);
        assert_eq!(names, ["A", "A_2", "A_2_2"]);
    }

    #[test]
    fn symbol_only_names_are_spelled_out() {
        assert_eq!(to_snake_case("$"), "dollar");
        assert_eq!(to_snake_case("$$"), "dollar_dollar");
        assert_eq!(to_snake_case("_"), "underscore");
        assert_eq!(to_snake_case("$foo"), "$foo");
        assert_eq!(to_pascal_case("$_"), "DollarUnderscore");
        assert_eq!(to_enum_variant("$"), "Dollar");
        assert_eq!(to_enum_variant("_"), "Underscore");
        assert_eq!(to_enum_variant(""), "Empty");
        assert_eq!(to_snake_case("☃"), "☃");
    }

    #[test]
    fn test_snake_case() {
        assert_eq!(to_snake_case("getUserById"), "get_user_by_id");
        assert_eq!(to_snake_case("HTMLElement"), "html_element");
        assert_eq!(to_snake_case("send"), "send");
    }

    #[test]
    fn test_snake_case_keeps_trailing_digits_with_word() {
        // Digits trailing a letter run stay attached. This matches
        // the historical wasm-bindgen typed-array naming convention.
        assert_eq!(to_snake_case("Float32Array"), "float32_array");
        assert_eq!(to_snake_case("Int8Array"), "int8_array");
        assert_eq!(to_snake_case("Uint8ClampedArray"), "uint8_clamped_array");
        assert_eq!(to_snake_case("BigInt64Array"), "big_int64_array");
        assert_eq!(to_snake_case("Float64"), "float64");
    }

    #[test]
    fn test_snake_case_non_ascii() {
        assert_eq!(to_snake_case("déjà"), "déjà");
        assert_eq!(to_snake_case("voilàLà2"), "voilà_là2");
    }

    #[test]
    fn test_pascal_case() {
        assert_eq!(to_pascal_case("readableStream"), "ReadableStream");
        assert_eq!(to_pascal_case("my_type"), "MyType");
    }

    #[test]
    fn test_spelling_pascal() {
        assert_eq!(spelling_pascal("text/plain"), "TextPlain");
        assert_eq!(spelling_pascal("b.c"), "BC");
        assert_eq!(spelling_pascal("a.b:c"), "ABC");
        assert_eq!(spelling_pascal("@cf/meta/llama-3"), "CfMetaLlama3");
        assert_eq!(
            spelling_pascal("{ value: string; ms?: number }"),
            "ValueStringMsNumber"
        );
        assert_eq!(
            spelling_pascal("(...rest: Partial<D>[]) => A"),
            "RestPartialDA"
        );
        assert_eq!(spelling_pascal("[string, number]"), "StringNumber");
        assert_eq!(spelling_pascal("1.5"), "15");
        assert_eq!(spelling_pascal(""), "Empty");
        assert_eq!(spelling_pascal("{  }"), "Empty");
        assert_eq!(spelling_pascal("*"), "Star");
        assert_eq!(spelling_pascal("$"), "Dollar");
        // A spelling `to_pascal_case` makes a name of keeps that name.
        for name in [
            "content-type",
            "set cookie",
            "fooBar",
            "HTMLElement",
            "$ref",
            "a_b",
            "v8",
        ] {
            assert_eq!(spelling_pascal(name), to_pascal_case(name), "{name}");
        }
    }

    #[test]
    fn test_keywords_not_escaped() {
        // A keyword is a name like any other here.
        assert_eq!(to_snake_case("type"), "type");
        assert_eq!(to_snake_case("match"), "match");
        assert_eq!(to_snake_case("return"), "return");
        assert_eq!(to_snake_case("raw"), "raw");
    }

    #[test]
    fn test_enum_variant() {
        assert_eq!(to_enum_variant("text"), "Text");
        assert_eq!(to_enum_variant("bytes"), "Bytes");
        assert_eq!(to_enum_variant("json"), "Json");
    }

    #[test]
    fn test_dedup_names_no_collision() {
        let mut names = vec!["Foo".to_string(), "Bar".to_string(), "Baz".to_string()];
        dedup_names(&mut names);
        assert_eq!(names, &["Foo", "Bar", "Baz"]);
    }

    #[test]
    fn test_dedup_names_collision() {
        // "text-plain" and "textPlain" both produce "TextPlain"
        let mut names = vec![
            "TextPlain".to_string(),
            "TextPlain".to_string(),
            "Other".to_string(),
        ];
        dedup_names(&mut names);
        assert_eq!(names, &["TextPlain", "TextPlain_2", "Other"]);
    }

    #[test]
    fn test_dedup_names_triple_collision() {
        let mut names = vec!["A".to_string(), "A".to_string(), "A".to_string()];
        dedup_names(&mut names);
        assert_eq!(names, &["A", "A_2", "A_3"]);
    }
}
