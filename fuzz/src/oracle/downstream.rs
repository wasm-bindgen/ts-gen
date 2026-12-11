//! Past validation (IR.md §12, §19): every stage is total on a valid IR,
//! under any profile.

use std::collections::{BTreeMap, BTreeSet};

use oxc_allocator::Allocator;
use oxc_parser::Parser;
use oxc_span::SourceType;
use ts_gen_abi::ir::{Arm, Base, Decl, Enum, Ir, Path, Type};
use ts_gen_abi::json::Json;
use ts_gen_abi::key::{Keys, Role};
use ts_gen_abi::layout::{self, Layouts, Signature};
use ts_gen_abi::profile::{Profile, Results};
use ts_gen_abi::{json, text, union};
use ts_gen_bridge::Error;

use crate::gen::{profile, valid};
use crate::oracle::names::field;
use crate::{gaps, lang, stage, Failure, Oracle, Source};

pub const LAYOUT: Oracle = Oracle {
    name: "layout-total",
    about: "a valid IR has a layout for every member, and for the variant each arm of a parameter's enum derives, and a JSON lowering, under any profile",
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
}

fn layout(src: &mut Source) -> Result<(), Failure> {
    let ir = valid::ir(src);
    let profile = profile::profile(src);
    let input = case(&ir, &profile);
    stage(&input);
    if let Some((key, e)) = unlaid(&ir, &profile).first() {
        return Err(Failure::new(
            format!("a valid member has no layout\n{e}\n\nin {key}"),
            &input,
        ));
    }
    let lowered = json::lower(&ir, &profile);
    lowered.pretty();
    match unexpanded(&ir, &lowered) {
        Some((key, what)) => Err(Failure::new(
            format!("a parameter isn't taken as §7 has it\n{what}\n\nin {key}"),
            &input,
        )),
        None => Ok(()),
    }
}

/// Each enum of `items` by its name, which is the enum's own in a
/// generated IR.
fn enums<'a>(items: &'a [Decl], out: &mut BTreeMap<&'a str, &'a Enum>) {
    for d in items {
        match d {
            Decl::Namespace(n) => enums(&n.items, out),
            Decl::Module(m) => enums(&m.items, out),
            Decl::Enum(e) => {
                out.insert(&e.name, e);
            }
            _ => {}
        }
    }
}

/// The first member of `ir` whose parameters aren't taken as §7 has
/// them, by its key. An import's parameter of an enum with a value arm,
/// no two arms of which derive one key, takes the enum expanded: each
/// payload arm, a base's and a `@fallback` too, derives the variant that
/// takes its payload in the enum's place, a key of its own, whatever the
/// bridge can tell apart, and several such parameters each on their own.
/// Any other takes its enum whole, and derives none. `lowered` says of
/// each parameter which it is.
fn unexpanded(ir: &Ir, lowered: &Json) -> Option<(String, String)> {
    let mut declared = BTreeMap::new();
    enums(&ir.items, &mut declared);
    fn arms<'e>(e: &'e Enum, declared: &BTreeMap<&str, &'e Enum>) -> Vec<&'e Arm> {
        let own = e.arms.iter().filter(|a| !a.payload.is_empty());
        let bases = e.extends.iter().filter_map(|b| b.segments.last());
        let bases = bases.filter_map(|b| declared.get(b.as_str()));
        own.chain(bases.flat_map(|b| arms(b, declared))).collect()
    }
    let buffer = |t: &Type| {
        let mut t = t;
        while let Type::Nullable(inner, _) = t {
            t = inner;
        }
        *t == Type::Buffer
    };
    let keys = Keys::new(ir);
    let members = keys.members();
    let Some(Json::Arr(said)) = field(lowered, "members") else {
        return Some((String::new(), "the JSON has no `members`".into()));
    };
    for (k, said) in members.iter().zip(said) {
        // The variants §7 has, and those `union::variants` counts before
        // it enumerates them: a `buffer` as each class it's one of too,
        // which a generated IR doesn't declare.
        let (mut wanted, mut counted) = (1, 1);
        for (at, p) in k.member.params.iter().enumerate() {
            let flag = match field(said, "params") {
                Some(Json::Arr(params)) => params.get(at).and_then(|p| field(p, "union")),
                _ => None,
            };
            // A type parameter in scope takes the bare name of an enum it
            // shadows.
            let shadowed = |path: &&Path| match (&path.base, path.segments.as_slice()) {
                (Base::Lexical, [n]) => k.cx.tparams.contains(&n.as_str()),
                _ => false,
            };
            let path = union::enum_path(&p.ty).filter(|path| !shadowed(path));
            let name = path.and_then(|path| path.segments.last());
            let arms = match name.and_then(|n| declared.get(n.as_str())) {
                Some(e) => arms(e, &declared),
                None => Vec::new(),
            };
            let valued = arms.iter().any(|a| !a.meta.attrs.fallback);
            let expands = matches!(k.role, Role::Import(_))
                && valued
                && union::clash(&keys, &p.ty, &k.cx).is_none();
            if flag != Some(&Json::Bool(expands)) {
                let what = format!("the JSON says `union` is {flag:?} of `{}`", p.name);
                return Some((k.key.clone(), what));
            }
            let arms: Vec<&Vec<Type>> = arms
                .iter()
                .filter(|_| expands)
                .map(|a| &a.payload)
                .collect();
            let handles = |arm: &&Vec<Type>| match arm.as_slice() {
                [t] if buffer(t) => 3,
                _ => 1,
            };
            wanted *= 1 + arms.len();
            counted *= match expands {
                true => 1 + arms.iter().map(handles).sum::<usize>(),
                false if buffer(&p.ty) => 3,
                false => 1,
            };
        }
        if !matches!(k.role, Role::Import(_)) || counted > union::MAX_VARIANTS {
            continue;
        }
        let derived = lang::variants(&keys, k);
        let apart: BTreeSet<&String> = derived.iter().map(|(key, _)| key).collect();
        if apart.len() != wanted - 1 || apart.contains(&k.key) {
            let derived: Vec<&str> = derived.iter().map(|(key, _)| key.as_str()).collect();
            let what = format!(
                "it derives {} variants of a key of their own, where its parameters' enums have {}\n{}",
                apart.len(),
                wanted - 1,
                derived.join("\n")
            );
            return Some((k.key.clone(), what));
        }
    }
    None
}

/// The members of `ir`, and the variants their parameters of an enum
/// derive (§7), that have no layout under `profile` where it carries
/// them, each by its key with the error.
fn unlaid(ir: &Ir, profile: &Profile) -> Vec<(String, String)> {
    let keys = Keys::new(ir);
    let l = Layouts::new(ir, profile);
    let mut out = Vec::new();
    let mut check = |key: &str, sig: layout::Result<Signature>| match sig {
        Ok(_) => {}
        Err(e) if limit(profile, &e.to_string()) => {}
        Err(e) => out.push((key.to_string(), e.to_string())),
    };
    for k in keys.members() {
        check(&k.key, l.member(&k, &[]));
        for (key, tys) in lang::variants(&keys, &k) {
            check(&key, l.member_as(&k, &[], Some(&tys)));
        }
    }
    out
}

/// What is wrong with an `Unsupported` of the bridge's, unless a listed
/// gap accounts for it.
pub(crate) fn unlisted(message: &str) -> Option<String> {
    let head = "the bridge refuses a valid IR, and no gap says why";
    (!gaps::refused(message)).then(|| format!("{head}\nunsupported: {message}"))
}

/// An `Unsupported` of the bridge's: the outcome when a listed gap
/// accounts for it, and a failure otherwise.
pub(crate) fn refusal(message: String, input: &str) -> Result<Outcome, Failure> {
    match unlisted(&message) {
        None => Ok(Outcome::Unsupported(message)),
        Some(wrong) => Err(Failure::new(wrong, input)),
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
    match parses(&bridge.js) {
        Ok(()) => Ok(Outcome::Generated),
        Err(e) => Err(Failure::new(
            format!("the glue doesn't parse\n{e}"),
            format!("{input}\n{}", bridge.js),
        )),
    }
}

/// The bridge's glue is a module of JS: the first error of its parse.
pub(crate) fn parses(js: &str) -> Result<(), String> {
    let allocator = Allocator::default();
    let parsed = Parser::new(&allocator, js, SourceType::mjs()).parse();
    match parsed.diagnostics.first() {
        None => Ok(()),
        Some(e) => Err(e.to_string()),
    }
}
