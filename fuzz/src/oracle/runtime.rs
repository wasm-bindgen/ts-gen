//! At run time (IR.md §10 to §13): a value crosses into the language and
//! back unchanged, whatever the profile carries it as.

use ts_gen_abi::profile::{BoxNone, Carrier, Profile, Results, Validation};
use ts_gen_abi::text;
use ts_gen_abi::validate::validate;
use ts_gen_bridge::Error;

use crate::gen::{data, profile};
use crate::oracle::downstream::{limit, refusal};
use crate::{lang, node, stage, Failure, Oracle, Source};

pub const ECHO: Oracle = Oracle {
    name: "runtime-echo",
    about: "a value sent through the language comes back as it went, under every profile, and leaves no allocation",
    check: echo,
    cost: 50,
};

/// How many values a case sends.
const ROUNDS: u32 = 12;

fn js_str(s: &str) -> String {
    let mut out = String::from("\"");
    for c in s.chars() {
        match c {
            '"' | '\\' => {
                out.push('\\');
                out.push(c);
            }
            '\n' => out.push_str("\\n"),
            c if (c as u32) < 0x20 || c == '\u{2028}' || c == '\u{2029}' => {
                out.push_str(&format!("\\u{:04x}", c as u32))
            }
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// How far a case got.
#[derive(Debug, PartialEq, Eq)]
pub enum Outcome {
    /// Echoed, under this many profiles.
    Ran(usize),
    /// No profile forwards the type's wire as it is.
    Skipped,
    NoNode,
}

fn echo(src: &mut Source) -> Result<(), Failure> {
    run(src).map(|_| ())
}

pub fn run(src: &mut Source) -> Result<Outcome, Failure> {
    let case = data::echo(src);
    let seed = src.below(1 << 16);
    // The echo forwards every result slot, which `results = single` spills.
    let moved = Profile {
        results: Results::Multi,
        jspi: false,
        ..profile::profile(src)
    };
    let printed = text::print(&case.ir);
    stage(&printed);
    if let Err(errors) = validate(&case.ir) {
        let lines: Vec<String> = errors.iter().map(ToString::to_string).collect();
        return Err(Failure::new(
            format!("an echo IR is invalid\n{}", lines.join("\n")),
            printed,
        ));
    }
    let mut profiles: Vec<Profile> = profile::PRESETS.iter().map(|p| p()).collect();
    if !profiles.contains(&moved) {
        profiles.push(moved);
    }
    let mut variants = Vec::new();
    for profile in &profiles {
        let name = profile.to_string().trim_end().replace('\n', ", ");
        let fail =
            |what: &str, e: String| Failure::new(format!("{what}\n{e}\n\nunder {name}"), &printed);
        let language = match lang::echo(&case.ir, profile) {
            Ok(Some(l)) => l,
            Ok(None) => continue,
            Err(e) if limit(profile, &e.to_string()) => continue,
            Err(e) => return Err(fail("an echo has no layout", e.to_string())),
        };
        let source = language;
        let language = wat::parse_str(&source).map_err(|e| {
            fail(
                "the language module doesn't assemble",
                format!("{e}\n{source}"),
            )
        })?;
        let bridge = match ts_gen_bridge::generate(&case.ir, profile, &language) {
            Ok(b) => b,
            Err(Error::Unsupported(m)) => {
                refusal(m, &printed).map_err(|f| fail(&f.message, String::new()))?;
                continue;
            }
            Err(e) if limit(profile, &e.to_string()) => continue,
            Err(e) => return Err(fail("an echo has no bridge", e.to_string())),
        };
        // `FUZZ_DUMP=<dir>` keeps what a case ran, to read or to run by hand.
        if let Some(dir) = std::env::var_os("FUZZ_DUMP") {
            let at = std::path::Path::new(&dir).join(variants.len().to_string());
            let _ = std::fs::create_dir_all(&at);
            let _ = std::fs::write(at.join("profile"), profile.to_string());
            let _ = std::fs::write(at.join("ir.tw"), &printed);
            let _ = std::fs::write(at.join("lang.wat"), &source);
            let _ = std::fs::write(at.join("bridge.js"), &bridge.js);
            let _ = std::fs::write(at.join("bridge.wat"), &bridge.wat);
        }
        variants.push(format!(
            "{{\"name\":{},\"unit\":{},\"host\":{},\"validation\":\"{}\",\"js\":{},\"bridge\":\"{}\",\"lang\":\"{}\"}}",
            js_str(&name),
            profile.box_none == BoxNone::Unit,
            profile.array == Carrier::Host,
            match profile.validation {
                Validation::On => "on",
                Validation::Untrusted => "untrusted",
                Validation::Off => "off",
            },
            js_str(&bridge.js),
            hex(&bridge.wasm),
            hex(&language)
        ));
    }
    if variants.is_empty() {
        return Ok(Outcome::Skipped);
    }
    let at = case.at.map_or("null".into(), |at| at.to_string());
    let request = format!(
        "{{\"shape\":{},\"at\":{at},\"seed\":{seed},\"rounds\":{ROUNDS},\"variants\":[{}]}}",
        case.shape.json(),
        variants.join(",")
    );
    match node::run(&request) {
        Ok(()) => Ok(Outcome::Ran(variants.len())),
        Err(node::Error::Failed(m)) => Err(Failure::new(
            format!("a value doesn't echo\n{m}\n\nseed {seed}"),
            printed,
        )),
        Err(node::Error::Missing) if std::env::var_os("CI").is_none() => Ok(Outcome::NoNode),
        Err(node::Error::Missing) => Err(Failure::new("Node 26+ is required under CI", printed)),
        Err(node::Error::Broken(m)) => Err(Failure::new(format!("the runner broke\n{m}"), printed)),
    }
}
