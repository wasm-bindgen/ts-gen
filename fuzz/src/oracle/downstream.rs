//! Past validation (IR.md §12, §19): every stage is total on a valid IR,
//! under any profile.

use oxc_allocator::Allocator;
use oxc_parser::Parser;
use oxc_span::SourceType;
use ts_gen_abi::ir::Ir;
use ts_gen_abi::key::Keys;
use ts_gen_abi::layout::{self, Layouts, Signature};
use ts_gen_abi::profile::{Profile, Results};
use ts_gen_abi::{json, protocol, text};
use ts_gen_bridge::Error;

use crate::gen::{profile, valid};
use crate::{lang, stage, Failure, Oracle, Source};

pub const LAYOUT: Oracle = Oracle {
    name: "layout-total",
    about: "a valid IR has a layout for every member and a JSON lowering, under any profile",
    check: layout,
    cost: 4,
};

pub const BRIDGE: Oracle = Oracle {
    name: "bridge-total",
    about: "a valid IR's bridge generates, or refuses it for a listed gap; its module validates and its glue parses",
    check: bridge,
    cost: 20,
};

/// The case as one text: the profile in comments over the IR.
pub(crate) fn case(ir: &Ir, profile: &Profile) -> String {
    let profile: Vec<String> = profile
        .to_string()
        .lines()
        .map(|l| format!("// {l}\n"))
        .collect();
    format!("{}{}", profile.concat(), text::print(ir))
}

/// What a profile doesn't carry, which isn't the IR's fault: a linear
/// carrier without a memory (§11), and under `results = single` a second
/// result that isn't a number or an `externref`, or a table of the
/// language's (§12).
pub(crate) fn limit(profile: &Profile, message: &str) -> bool {
    let single = profile.results == Results::Single;
    let table = format!("it must export `{}` (Table)", profile.name(protocol::TABLE));
    profile.memory.is_none() && message.contains("needs a linear memory")
        || single && message.contains("can't spill")
        || single && message.contains(&table)
}

fn layout(src: &mut Source) -> Result<(), Failure> {
    let ir = valid::ir(src);
    let profile = profile::profile(src);
    let input = case(&ir, &profile);
    stage(&input);
    let keys = Keys::new(&ir);
    let l = Layouts::new(&ir, &profile);
    let check = |key: &str, sig: layout::Result<Signature>| match sig {
        Ok(_) => Ok(()),
        Err(e) if limit(&profile, &e.to_string()) => Ok(()),
        Err(e) => Err(Failure::new(
            format!("a valid member has no layout\n{e}\n\nin {key}"),
            &input,
        )),
    };
    for k in keys.members() {
        check(&k.key, l.member(&k, &[]))?;
        for (key, tys) in lang::variants(&keys, &k) {
            check(&key, l.member_as(&k, &[], Some(&tys)))?;
        }
    }
    json::lower(&ir, &profile).pretty();
    Ok(())
}

/// What the bridge refuses of a valid IR, by the shape of its message with
/// `…` for any text and `#` for an integer, and the title of the README's
/// gap that accounts for it. A refusal of any other shape is a failure.
pub(crate) const REFUSALS: &[(&str, &str)] = &[
    (
        "`….new…` and `….new…` can't be told apart by their arguments",
        "Two constructors of an exported class",
    ),
    (
        "`…`: the payload `…` mixes GC and other values inside a linear `T[]`",
        "A GC value in a linear array's payload",
    ),
    ("an arm test for `\"…\"`", "A literal type tested from JS"),
    ("an arm test for `#`", "A literal type tested from JS"),
    ("an arm test for `true`", "A literal type tested from JS"),
    ("an arm test for `false`", "A literal type tested from JS"),
    (
        "an arm test for `fn(…`",
        "A recursive alias where the bridge tests or translates",
    ),
    (
        "an arm test for `(fn(…`",
        "A recursive alias where the bridge tests or translates",
    ),
    (
        "translating `fn(…`",
        "A recursive alias where the bridge tests or translates",
    ),
    (
        "translating `(fn(…`",
        "A recursive alias where the bridge tests or translates",
    ),
];

/// Whether `message` is of `shape`: its text, with anything for each `…`,
/// or an integer for its `#`.
pub(crate) fn shaped(shape: &str, message: &str) -> bool {
    if let Some((before, after)) = shape.split_once('#') {
        let number = message.strip_prefix(before);
        let number = number.and_then(|m| m.strip_suffix(after));
        return number.is_some_and(|n| n.parse::<i64>().is_ok());
    }
    let mut parts = shape.split('…');
    let Some(mut rest) = message.strip_prefix(parts.next().unwrap_or("")) else {
        return false;
    };
    let parts: Vec<&str> = parts.collect();
    let Some((last, middle)) = parts.split_last() else {
        return rest.is_empty();
    };
    for part in middle {
        match rest.find(part) {
            Some(at) => rest = &rest[at + part.len()..],
            None => return false,
        }
    }
    rest.ends_with(last)
}

/// An `Unsupported` of the bridge's: the outcome when the README accounts
/// for it, and a failure otherwise.
pub(crate) fn refusal(message: String, input: &str) -> Result<Outcome, Failure> {
    match REFUSALS.iter().any(|(shape, _)| shaped(shape, &message)) {
        true => Ok(Outcome::Unsupported(message)),
        false => Err(Failure::new(
            format!("the bridge refuses a valid IR, and the README doesn't say why\nunsupported: {message}"),
            input,
        )),
    }
}

/// The export a "must export" error of the bridge asks the language for.
fn asked(e: &Error) -> Option<&str> {
    let Error::Module(m) = e else {
        return None;
    };
    m.strip_prefix("it must export `")?.strip_suffix('`')
}

/// How far a valid IR got.
#[derive(Debug, PartialEq, Eq)]
pub enum Outcome {
    Generated,
    /// Valid, and not implemented by the bridge yet.
    Unsupported(String),
    /// Past what the profile carries.
    Limit,
}

fn bridge(src: &mut Source) -> Result<(), Failure> {
    generate(src).map(|_| ())
}

pub fn generate(src: &mut Source) -> Result<Outcome, Failure> {
    let ir = valid::ir(src);
    let profile = profile::profile(src);
    // Whether the language takes a keyed member by its mono variants.
    let mono = src.flip();
    bridged(&ir, &profile, mono)
}

/// The bridge of `ir` over its pass-through language module.
fn bridged(ir: &Ir, profile: &Profile, mono: bool) -> Result<Outcome, Failure> {
    let input = case(ir, profile);
    stage(&input);
    let mut exports: Vec<String> = Vec::new();
    let bridge = loop {
        let language = match lang::passthrough(ir, profile, &exports, mono) {
            Ok(l) => l,
            Err(e) if limit(profile, &e.to_string()) => return Ok(Outcome::Limit),
            Err(e) => {
                return Err(Failure::new(
                    format!("the language module has no layout\n{e}"),
                    input,
                ))
            }
        };
        let language = wat::parse_str(&language).map_err(|e| {
            Failure::new(
                format!("the language module doesn't assemble\n{e}"),
                format!("{input}\n{language}"),
            )
        })?;
        match ts_gen_bridge::generate(ir, profile, &language) {
            Ok(b) => break b,
            Err(Error::Unsupported(m)) => return refusal(m, &input),
            Err(e) if limit(profile, &e.to_string()) => return Ok(Outcome::Limit),
            Err(e) => match asked(&e) {
                Some(name) if !exports.iter().any(|x| x == name) => exports.push(name.into()),
                _ => {
                    return Err(Failure::new(
                        format!("a valid IR has no bridge\n{e}"),
                        input,
                    ))
                }
            },
        }
    };
    parses(&bridge.js, &input).map(|()| Outcome::Generated)
}

/// The bridge's glue is a module of JS.
pub(crate) fn parses(js: &str, input: &str) -> Result<(), Failure> {
    let allocator = Allocator::default();
    let parsed = Parser::new(&allocator, js, SourceType::mjs()).parse();
    match parsed.diagnostics.first() {
        None => Ok(()),
        Some(e) => Err(Failure::new(
            format!("the glue doesn't parse\n{e}"),
            format!("{input}\n{js}"),
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Each refusal the oracles take is a gap the README lists, with its
    /// issue.
    #[test]
    fn refusals_are_listed() {
        let readme = include_str!("../../README.md");
        for (shape, gap) in REFUSALS {
            assert!(
                readme.contains(&format!("* **{gap}**\n  ([#")),
                "{shape}: {gap}"
            );
        }
    }

    /// Each gap has an issue, where its step is deleted from.
    #[test]
    fn gaps_link_issues() {
        let readme = include_str!("../../README.md");
        let gaps = readme.split("\n## Gaps\n").nth(1).unwrap();
        let mut lines = gaps.lines().peekable();
        while let Some(line) = lines.next() {
            if line.starts_with("* **") {
                let next = lines.peek().copied().unwrap_or_default();
                assert!(next.starts_with("  ([#"), "{line}");
            }
        }
    }

    #[test]
    fn shapes_match() {
        let told = "`C.new()` and `C.new:m()` can't be told apart by their arguments";
        assert!(shaped(REFUSALS[0].0, told));
        assert!(!shaped(
            REFUSALS[0].0,
            "`f(str)` and `f(Str)` can't be told apart by their arguments"
        ));
        assert!(shaped("an arm test for `#`", "an arm test for `-128`"));
        assert!(!shaped("an arm test for `#`", "an arm test for `Any`"));
        assert!(!shaped("an arm test for `fn(…`", "an arm test for `Any`"));
    }
}
