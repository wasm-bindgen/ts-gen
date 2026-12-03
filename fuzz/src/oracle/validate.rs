//! Static validation (IR.md's validation errors): `validate` is total, it
//! accepts every valid IR, and it rejects each rule's violation.

use ts_gen_abi::text;
use ts_gen_abi::validate::{validate_with, Options};

use crate::gen::mutate::MUTATIONS;
use crate::gen::{syntax, valid};
use crate::{stage, Failure, Oracle, Source};

pub const TOTAL: Oracle = Oracle {
    name: "validate-total",
    about:
        "validating any IR the grammar writes gives a verdict, with every name resolved or opaque",
    check: total,
    cost: 1,
};

pub const ACCEPTS: Oracle = Oracle {
    name: "validate-accepts",
    about: "an IR built valid from the spec's rules validates",
    check: accepts,
    cost: 1,
};

pub const REJECTS: Oracle = Oracle {
    name: "validate-rejects",
    about: "a valid IR with one rule broken is rejected, for that rule",
    check: rejects,
    cost: 1,
};

fn rejects(src: &mut Source) -> Result<(), Failure> {
    let mut ir = valid::ir(src);
    let mutation = &MUTATIONS[src.below(MUTATIONS.len())];
    if !(mutation.apply)(&mut ir, src) {
        return Ok(());
    }
    let printed = text::print(&ir);
    stage(&printed);
    let name = mutation.name;
    match validate_with(&ir, Options::default()) {
        Ok(()) => Err(Failure::new(
            format!("a broken rule validates: {name}"),
            printed,
        )),
        Err(errors) if errors.iter().any(|e| e.message.contains(mutation.rule)) => Ok(()),
        Err(errors) => {
            let lines: Vec<String> = errors.iter().map(|e| e.to_string()).collect();
            Err(Failure::new(
                format!(
                    "a broken rule is rejected for another: {name}\nwants: {}\n{}",
                    mutation.rule,
                    lines.join("\n")
                ),
                printed,
            ))
        }
    }
}

fn accepts(src: &mut Source) -> Result<(), Failure> {
    let ir = valid::ir(src);
    let printed = text::print(&ir);
    stage(&printed);
    match validate_with(&ir, Options::default()) {
        Ok(()) => Ok(()),
        Err(errors) => {
            // Positions are of the printed text.
            let ir = text::parse(&printed)
                .map_err(|e| Failure::new(format!("a valid IR doesn't parse\n{e}"), &printed))?;
            let errors = validate_with(&ir, Options::default())
                .err()
                .unwrap_or(errors);
            let lines: Vec<String> = errors.iter().map(|e| e.to_string()).collect();
            Err(Failure::new(
                format!("a valid IR is rejected\n{}", lines.join("\n")),
                printed,
            ))
        }
    }
}

fn total(src: &mut Source) -> Result<(), Failure> {
    let ir = syntax::ir(src);
    stage(&text::print(&ir));
    for allow_unresolved in [false, true] {
        let _ = validate_with(
            &ir,
            Options {
                allow_unresolved,
                libs: &[],
            },
        );
    }
    Ok(())
}
