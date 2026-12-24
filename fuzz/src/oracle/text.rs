//! The text format (IR.md §2, §21): `print` writes what `parse` reads back
//! equal, and `parse` is total.

use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use ts_gen_abi::ir::Ir;
use ts_gen_abi::text;

use crate::gen::syntax;
use crate::{stage, Failure, Oracle, Source};

pub const ROUNDTRIP: Oracle = Oracle {
    name: "text-roundtrip",
    about: "a generated IR, and a generated type, print to text that parses back equal",
    check: roundtrip,
    cost: 1,
};

pub const REPARSE: Oracle = Oracle {
    name: "text-reparse",
    about:
        "edited text parses or is an error, and what parses prints to text that parses back equal",
    check: reparse,
    cost: 1,
};

fn roundtrip(src: &mut Source) -> Result<(), Failure> {
    let t = syntax::ty(src);
    let spelled = text::print_type(&t);
    stage(&spelled);
    match text::parse_type(&spelled) {
        Ok(back) if back == t => {}
        Ok(back) => {
            return Err(Failure::new(
                format!(
                    "a printed type reads back different\n{}",
                    first_difference(&t, &back)
                ),
                spelled,
            ))
        }
        Err(e) => {
            return Err(Failure::new(
                format!("a printed type doesn't parse\n{e}\n{t:?}"),
                spelled,
            ))
        }
    }
    reads_back(&syntax::ir(src), "a printed IR")
}

/// `parse(print(ir)) == ir`, and the text is a fixed point of
/// `print ∘ parse`.
pub fn reads_back(ir: &Ir, what: &str) -> Result<(), Failure> {
    let printed = text::print(ir);
    stage(&printed);
    let back = match text::parse(&printed) {
        Ok(back) => back,
        Err(e) => return Err(Failure::new(format!("{what} doesn't parse\n{e}"), printed)),
    };
    if back != *ir {
        return Err(Failure::new(
            format!(
                "{what} reads back different\n{}",
                first_difference(ir, &back)
            ),
            printed,
        ));
    }
    let again = text::print(&back);
    if again != printed {
        return Err(Failure::new(
            format!("{what} isn't a fixed point of print\n{again}"),
            printed,
        ));
    }
    Ok(())
}

/// The first line the two values' debug renderings differ at, positions
/// aside.
fn first_difference<T: std::fmt::Debug>(want: &T, got: &T) -> String {
    let (want, got) = (format!("{want:#?}"), format!("{got:#?}"));
    let position = |l: &&str| {
        let l = l.trim_start();
        !l.starts_with("line: ") && !l.starts_with("col: ")
    };
    let (mut a, mut b) = (want.lines().filter(position), got.lines().filter(position));
    loop {
        match (a.next(), b.next()) {
            (Some(x), Some(y)) if x == y => {}
            (x, y) => {
                return format!(
                    "  wrote: {}\n  read:  {}",
                    x.unwrap_or("(nothing)").trim(),
                    y.unwrap_or("(nothing)").trim()
                )
            }
        }
    }
}

fn reparse(src: &mut Source) -> Result<(), Failure> {
    let corpus = corpus();
    let base = if !corpus.is_empty() && src.flip() {
        src.pick(corpus).clone()
    } else {
        text::print(&syntax::ir(src))
    };
    let mut toks = tokens(&base);
    for _ in 0..1 + src.count(3) {
        edit(&mut toks, src);
    }
    let edited = toks.join(" ");
    stage(&edited);
    match text::parse(&edited) {
        Ok(ir) => reads_back(&ir, "the IR edited text parses to")
            .map_err(|f| Failure::new(format!("{}\nfrom the text:\n{edited}", f.message), f.input)),
        Err(_) => Ok(()),
    }
}

/// Words an edit puts in: every keyword and punctuation the lexer knows,
/// and a token of each other kind.
const WORDS: &[&str] = &[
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
    "type",
    "match",
    "keyof",
    "union",
    "undefined",
    "null",
    "true",
    "false",
    "never",
    "unit",
    "str",
    "u8",
    "buffer",
    "arr",
    "future",
    "Any",
    "err",
    "Str",
    "Vec",
    "Arr",
    "Tuple",
    "js",
    "fallback",
    "once",
    "feature",
    "deprecated",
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
    "unshared",
    "A",
    "x",
    "...",
    "->",
    "=>",
    "{",
    "}",
    "(",
    ")",
    "[",
    "]",
    "<",
    ">",
    ",",
    ";",
    ":",
    ".",
    "|",
    "=",
    "?",
    "@",
    "*",
    "1",
    "-1",
    "0.5",
    "1e21",
    "\"s\"",
    "\"\"",
    "/// doc\n",
    "// note\n",
];

fn edit(toks: &mut Vec<String>, src: &mut Source) {
    let at = src.below(toks.len() + 1);
    let word = src.pick(WORDS).to_string();
    match src.below(5) {
        0 if at < toks.len() => {
            toks.remove(at);
        }
        1 if at < toks.len() => toks.insert(at, toks[at].clone()),
        2 if at + 1 < toks.len() => toks.swap(at, at + 1),
        3 if at < toks.len() => toks[at] = word,
        _ => toks.insert(at, word),
    }
}

/// `text` as words an edit can move: a string, a comment with its line
/// end, a run of name characters or digits, or one other character.
fn tokens(text: &str) -> Vec<String> {
    let chars: Vec<char> = text.chars().collect();
    let mut out = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        let start = i;
        if c.is_whitespace() {
            i += 1;
            continue;
        } else if c == '"' {
            i += 1;
            while i < chars.len() && chars[i] != '"' && chars[i] != '\n' {
                i += if chars[i] == '\\' { 2 } else { 1 };
            }
            i = (i + 1).min(chars.len());
        } else if c == '/' && chars.get(i + 1) == Some(&'/') {
            while i < chars.len() && chars[i] != '\n' {
                i += 1;
            }
            i = (i + 1).min(chars.len());
        } else if c.is_alphanumeric() || c == '_' || c == '$' || c == '-' {
            i += 1;
            while i < chars.len() && (chars[i].is_alphanumeric() || matches!(chars[i], '_' | '$')) {
                i += 1;
            }
            if chars[start..i] == ['-'] && chars.get(i) == Some(&'>') {
                i += 1;
            }
        } else if chars[i..].starts_with(&['.', '.', '.']) {
            i += 3;
        } else if chars[i..].starts_with(&['=', '>']) {
            i += 2;
        } else {
            i += 1;
        }
        out.push(chars[start..i.min(chars.len())].iter().collect());
    }
    out
}

/// The repository's IR files, as bases for edits.
fn corpus() -> &'static [String] {
    static CORPUS: OnceLock<Vec<String>> = OnceLock::new();
    CORPUS.get_or_init(|| {
        corpus_files()
            .into_iter()
            .filter_map(|p| std::fs::read_to_string(p).ok())
            .filter(|s| s.len() < 16 * 1024)
            .collect()
    })
}

/// Every IR text file the repository keeps: the abi sample, the lowering
/// goldens and the bridge fixtures.
pub fn corpus_files() -> Vec<PathBuf> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
    let mut out = vec![root.join("abi/testdata/sample.tw")];
    let mut dir = |dir: &str, pick: &dyn Fn(&Path) -> Option<PathBuf>| {
        let Ok(entries) = std::fs::read_dir(root.join(dir)) else {
            return;
        };
        out.extend(entries.flatten().filter_map(|e| pick(&e.path())));
    };
    dir("tests/lower", &|p| {
        (p.extension()? == "tw").then(|| p.to_path_buf())
    });
    dir("bridge/tests/fixtures", &|p| {
        let ir = p.join("ir.ts");
        ir.exists().then_some(ir)
    });
    out.sort();
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tokens_keep_strings_comments_and_arrows_whole() {
        assert_eq!(
            tokens("f(a: \"x y\\\"\"): fn(...T) -> u8; // c\n=> -1"),
            [
                "f",
                "(",
                "a",
                ":",
                "\"x y\\\"\"",
                ")",
                ":",
                "fn",
                "(",
                "...",
                "T",
                ")",
                "->",
                "u8",
                ";",
                "// c\n",
                "=>",
                "-1"
            ]
        );
    }

    #[test]
    fn first_difference_names_the_line() {
        let d = first_difference(&vec![1, 2, 3], &vec![1, 5, 3]);
        assert_eq!(d, "  wrote: 2,\n  read:  5,");
    }
}
