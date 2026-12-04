//! Past validation (IR.md §12, §19): every stage is total on a valid IR,
//! under any profile.

use oxc_allocator::Allocator;
use oxc_parser::Parser;
use oxc_span::SourceType;
use ts_gen_abi::ir::Ir;
use ts_gen_abi::key::Keys;
use ts_gen_abi::layout::{self, Layouts, Signature};
use ts_gen_abi::profile::{Profile, Results};
use ts_gen_abi::{json, text};
use ts_gen_bridge::Error;

use crate::gen::{profile, valid};
use crate::{gaps, lang, stage, Failure, Oracle, Source};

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
/// result that isn't a number or an `externref` (§12).
pub(crate) fn limit(profile: &Profile, message: &str) -> bool {
    let single = profile.results == Results::Single;
    profile.memory.is_none() && message.contains("needs a linear memory")
        || single && message.contains("can't spill")
        || gaps::table_is_the_limit(profile, message)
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

/// An `Unsupported` of the bridge's: the outcome when a listed gap
/// accounts for it, and a failure otherwise.
pub(crate) fn refusal(message: String, input: &str) -> Result<Outcome, Failure> {
    match gaps::refused(&message) {
        true => Ok(Outcome::Unsupported(message)),
        false => Err(Failure::new(
            format!("the bridge refuses a valid IR, and no gap says why\nunsupported: {message}"),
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
