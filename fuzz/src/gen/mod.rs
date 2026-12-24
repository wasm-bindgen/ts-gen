//! Generators of [`ts_gen_abi::ir::Ir`] values, each reading its decisions
//! from a [`Source`].

pub mod data;
pub mod dts;
pub mod matrix;
pub mod mutate;
pub mod profile;
pub mod syntax;
pub mod valid;

use ts_gen_abi::ir::BUILTIN_TYPE_NAMES;

use crate::source::Source;

const IDENTS: &[&str] = &[
    "A", "B", "C", "T", "K", "Foo", "Bar", "x", "y", "value", "init", "$result", "_a", "a1", "été",
    "Ω",
];

/// IR.md §2's contextual keywords.
const KEYWORDS: &[&str] = &[
    "ir",
    "lib",
    "with",
    "namespace",
    "class",
    "interface",
    "struct",
    "enum",
    "extends",
    "implements",
    "static",
    "get",
    "set",
    "new",
    "const",
    "export",
    "module",
    "throws",
    "mut",
    "fn",
    "as",
    "in",
];

/// Words the grammar gives a meaning in one position, which are names in
/// every other.
const SOFT: &[&str] = &[
    "type",
    "match",
    "keyof",
    "union",
    "undefined",
    "null",
    "true",
    "false",
    "never",
    "bigint",
    "BigInt",
    "name",
    "object",
    "index",
    "delete",
    "symbol",
    "this",
    "args",
    "super",
    "let",
    "cancel",
    "js",
    "fallback",
    "once",
    "feature",
    "deprecated",
    "unshared",
    "default",
];

/// Names the text writes as strings.
const STRINGS: &[&str] = &[
    "content-type",
    "",
    "a b",
    "1x",
    "a\"b",
    "a\\b",
    "a\nb",
    "\t",
    "\u{1}",
    "a.b",
    "x/y",
    "//",
    "/// doc",
    "🦀",
    "-1",
    "@js",
    "a\r",
];

const DOC_LINES: &[&str] = &[
    "",
    "text",
    " leading",
    "trailing ",
    "/slash",
    "// comment",
    "été",
    "a\tb",
    "@js(name = \"x\")",
    "\r",
    "\"quoted\" \\ text",
];

/// An identifier: a plain one, a keyword or a built-in type name.
fn ident(src: &mut Source) -> String {
    match src.below(8) {
        0..=4 => src.pick(IDENTS),
        5 => src.pick(KEYWORDS),
        6 => src.pick(SOFT),
        _ => src.pick(BUILTIN_TYPE_NAMES),
    }
    .to_string()
}

/// Any name: an identifier, or one the text quotes.
fn name(src: &mut Source) -> String {
    match src.below(8) {
        7 => src.pick(STRINGS).to_string(),
        _ => ident(src),
    }
}

fn string(src: &mut Source) -> String {
    match src.below(4) {
        0 | 1 => ident(src),
        2 => src.pick(STRINGS).to_string(),
        _ => src.pick(DOC_LINES).to_string(),
    }
}

fn doc(src: &mut Source) -> Option<String> {
    if !src.chance(48) {
        return None;
    }
    let lines: Vec<&str> = (0..1 + src.count(3))
        .map(|_| *src.pick(DOC_LINES))
        .collect();
    Some(lines.join("\n"))
}
