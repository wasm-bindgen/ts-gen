//! Reach, where a generic keys its type parameter (LOWERING.md, "Reach"):
//! an interface named as that parameter is a `type interface` while the
//! generic only keys it, and whole once a member has a value of it cross.
//!
//! A case of [`matrix`] is held against its control, the same text
//! without the member. Where the control leaves `Settings` whole the
//! case says nothing, and is skipped. Where it reduces `Settings`, a
//! member that has a value cross ([`Expect::V`]) lowers to a `Settings`
//! that is whole, and a `Base` it extends too. Any member lowers to an
//! IR that validates.

use std::collections::BTreeMap;
use std::sync::{Mutex, OnceLock};

use ts_gen::lower::{lower_with, Options};
use ts_gen_abi::ir::{Decl, Ir};
use ts_gen_abi::text;
use ts_gen_abi::validate::{self, validate_with};

use crate::gen::matrix::{self, Case, Expect};
use crate::{stage, Failure, Oracle, Source};

pub const MATRIX: Oracle = Oracle {
    name: "reach-matrix",
    about: "an interface a generic keys is whole where a member of the generic has a value of it cross, and lowers to an IR that validates",
    check: reach_matrix,
    cost: 8,
};

/// What is wrong with a case.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Kind {
    /// `Settings` or `Base` is a `type interface`, and a value of it
    /// crosses.
    Reduced,
    /// The text has errors, or its IR doesn't validate.
    Invalid,
}

impl Kind {
    pub fn what(self) -> &'static str {
        match self {
            Kind::Reduced => "a value's interface reduced",
            Kind::Invalid => "a text of the matrix lowers to no IR that validates",
        }
    }
}

pub enum Verdict {
    /// The case has no text, or its control leaves `Settings` whole.
    Skipped,
    Held,
    Failed(Kind, Failure),
}

/// What `ts-gen --ir` lowers with: the std lib IR, and nothing else set.
fn options() -> &'static Options {
    static OPTIONS: OnceLock<Options> = OnceLock::new();
    OPTIONS.get_or_init(|| Options {
        with: vec![text::parse(ts_gen_abi::STD_IR).unwrap()],
        ..Default::default()
    })
}

/// The IR of `dts`, as `ts-gen --ir` lowers it against the std lib and
/// validates it, or what is wrong with it: the errors, and the IR they
/// are of, where it has one.
fn lower(dts: &str) -> Result<Ir, (String, Option<Ir>)> {
    let parsed = ts_gen::parse_source(dts, None);
    let (module, gctx) = parsed.map_err(|e| (format!("the text doesn't parse\n{e}"), None))?;
    if gctx.diagnostics.has_errors() {
        let errors = gctx.diagnostics.render(false);
        return Err((format!("the text has errors\n{errors}"), None));
    }
    let options = options();
    let ir = lower_with(&module, &gctx, options).ir;
    let checks = validate::Options {
        libs: &options.with,
        ..Default::default()
    };
    match validate_with(&ir, checks) {
        Ok(()) => Ok(ir),
        Err(es) => {
            let errors: Vec<String> = es.iter().map(ToString::to_string).collect();
            Err((errors.join("\n"), Some(ir)))
        }
    }
}

/// Whether the interface `name` of `items` is a `type interface`.
fn is_map(items: &[Decl], name: &str) -> bool {
    items.iter().any(|d| match d {
        Decl::Namespace(n) => is_map(&n.items, name),
        Decl::Module(m) => is_map(&m.items, name),
        Decl::Class(c) => c.type_level && c.name == name,
        _ => false,
    })
}

/// The text of `case` and the IR it lowers to, as a failure's input.
fn input(case: &Case, dts: &str, ir: Option<&Ir>) -> String {
    let ir = ir.map(|ir| format!("\n// lowers to:\n{}", text::print(ir)));
    format!("// {}\n{dts}{}", case.id(), ir.unwrap_or_default())
}

fn invalid(case: &Case, dts: &str, (errors, ir): (String, Option<Ir>)) -> Failure {
    let what = Kind::Invalid.what();
    let member = case.member().name;
    Failure::new(
        format!("{what}\nwith the member `{member}`\n{errors}"),
        input(case, dts, ir.as_ref()),
    )
}

/// Whether the control of `case` reduces `Settings`: its context's text
/// with the empty member, which is lowered once in a run.
pub fn control(case: &Case) -> Result<bool, Failure> {
    static CONTROLS: Mutex<BTreeMap<Case, Result<bool, Failure>>> = Mutex::new(BTreeMap::new());
    let case = case.control();
    if let Some(known) = CONTROLS.lock().unwrap().get(&case) {
        return known.clone();
    }
    let reduced = match case.text() {
        None => Ok(false),
        Some(dts) => {
            stage(&dts);
            match lower(&dts) {
                Ok(ir) => Ok(is_map(&ir.items, "Settings")),
                Err(what) => Err(invalid(&case, &dts, what)),
            }
        }
    };
    CONTROLS.lock().unwrap().insert(case, reduced.clone());
    reduced
}

/// Holds `case` to what its member says of `Settings`.
pub fn check(case: &Case) -> Verdict {
    let Some(dts) = case.text() else {
        return Verdict::Skipped;
    };
    match control(case) {
        Ok(true) => {}
        Ok(false) => return Verdict::Skipped,
        Err(f) => return Verdict::Failed(Kind::Invalid, f),
    }
    stage(&dts);
    let ir = match lower(&dts) {
        Ok(ir) => ir,
        Err(what) => return Verdict::Failed(Kind::Invalid, invalid(case, &dts, what)),
    };
    let member = case.member();
    if member.expect != Expect::V {
        return Verdict::Held;
    }
    let names = ["Settings", "Base"];
    let names = &names[..1 + case.has_base() as usize];
    let Some(name) = names.iter().find(|name| is_map(&ir.items, name)) else {
        return Verdict::Held;
    };
    let what = Kind::Reduced.what();
    let member = member.name;
    let line = format!("`{name}` is a `type interface`, with the member `{member}`");
    let failure = Failure::new(format!("{what}\n{line}"), input(case, &dts, Some(&ir)));
    Verdict::Failed(Kind::Reduced, failure)
}

/// The cases a seed draws until one says something.
const DRAWS: usize = 4;

/// What the cases of a seed come to: the verdict of the first that says
/// something, and `Skipped` where none of them does.
pub fn drawn(src: &mut Source) -> Verdict {
    for _ in 0..DRAWS {
        match check(&matrix::case(src)) {
            Verdict::Skipped => continue,
            verdict => return verdict,
        }
    }
    Verdict::Skipped
}

fn reach_matrix(src: &mut Source) -> Result<(), Failure> {
    match drawn(src) {
        Verdict::Skipped | Verdict::Held => Ok(()),
        Verdict::Failed(_, f) => Err(f),
    }
}
