//! Every oracle holds over a fixed range of seeds, so a regression in a
//! stage, or in a generator, fails here with the seed that replays it:
//! `cargo run -p ts-gen-fuzz -- <oracle> --seed <n>`. `FUZZ_SEEDS` widens
//! the range.

use ts_gen_abi::text;
use ts_gen_abi::validate::validate;
use ts_gen_fuzz::gen::mutate::MUTATIONS;
use ts_gen_fuzz::gen::{syntax, valid};
use ts_gen_fuzz::oracle::downstream::{generate, Outcome};
use ts_gen_fuzz::oracle::runtime;
use ts_gen_fuzz::oracle::text::{corpus_files, reads_back};
use ts_gen_fuzz::{run_seed, seed_bytes, Source, ORACLES};

fn seeds() -> u64 {
    std::env::var("FUZZ_SEEDS")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(5000)
}

#[test]
fn oracles_hold() {
    for o in ORACLES {
        for seed in 0..seeds() / o.cost {
            if let Err(f) = run_seed(o, seed, true) {
                panic!("{} --seed {seed}\n{}\n\n{}", o.name, f.message, f.input);
            }
        }
    }
}

#[test]
fn corpus_reads_back() {
    let files = corpus_files();
    assert!(files.len() > 20, "the corpus moved: {} files", files.len());
    for path in files {
        let src = std::fs::read_to_string(&path).unwrap();
        let ir = text::parse(&src).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
        if let Err(f) = reads_back(&ir, "the IR") {
            panic!("{}: {}", path.display(), f.message);
        }
    }
}

/// Each construct's name in the model's debug rendering.
const CONSTRUCTS: &[&str] = &[
    "Namespace",
    "Class",
    "Enum",
    "Module",
    "Member",
    "Alias",
    "Assoc",
    "Interface",
    "ExportName",
    "Method",
    "Get",
    "Set",
    "New",
    "Subtype",
    "In",
    "KeyOf",
    "Int",
    "Alias",
    "Lexical",
    "Root",
    "Unit",
    "Never",
    "Scalar",
    "Str",
    "Any",
    "ScalarBox",
    "StrBox",
    "BigInt",
    "BigIntBox",
    "Buffer",
    "UnitBox",
    "Vec",
    "VecBox",
    "Array",
    "ArrBox",
    "Tuple",
    "TupleBox",
    "Future",
    "Fn",
    "View",
    "Nullable",
    "Named",
    "Lit",
    "Index",
    "Literal",
    "ClassPred",
    "Name",
    "Object",
    "Symbol",
    "This",
    "Args",
    "Super",
    "Let",
    "Cancel",
    "Param",
    "Undefined",
    "Spread",
    "Fill",
    "Expr",
    "Ref",
    "Bool",
    "Null",
];

/// The constructs of `CONSTRUCTS` that `generate` never writes.
fn never_generated(generate: fn(&mut Source) -> ts_gen_abi::ir::Ir) -> Vec<&'static str> {
    let mut seen = String::new();
    for seed in 0..2000 {
        let bytes = seed_bytes(seed);
        seen.push_str(&format!("{:?}", generate(&mut Source::new(&bytes))));
    }
    let words: std::collections::HashSet<&str> =
        seen.split(|c: char| !c.is_alphanumeric()).collect();
    let missing = CONSTRUCTS.iter().filter(|c| !words.contains(**c));
    missing.copied().collect()
}

/// The generator reaches every construct of the model, so no production of
/// the grammar goes unchecked.
#[test]
fn syntax_covers_the_model() {
    assert_eq!(never_generated(syntax::ir), [""; 0]);
}

/// What the valid generator doesn't build yet, so the stages past
/// validation aren't fuzzed on it: keyed types (§13), `@js(this)`, which
/// isn't supported, and the templates past a permutation (§7).
const NOT_BUILT_VALID: &[&str] = &[
    "Assoc", "KeyOf", "Index", "This", "Super", "Let", "Cancel", "Fill", "Expr", "Ref",
];

#[test]
fn valid_covers_the_model() {
    assert_eq!(never_generated(valid::ir), NOT_BUILT_VALID);
}

/// Each mutation finds a site in some valid IR, and the validator rejects
/// what it leaves, for the mutation's rule.
#[test]
fn every_mutation_applies() {
    for m in MUTATIONS {
        let rejected = (0..2000).any(|seed| {
            let bytes = seed_bytes(seed);
            let mut src = Source::new(&bytes);
            let mut ir = valid::ir(&mut src);
            (m.apply)(&mut ir, &mut src)
                && validate(&ir).is_err_and(|es| es.iter().any(|e| e.message.contains(m.rule)))
        });
        assert!(rejected, "{} never applies", m.name);
    }
}

/// Most valid IRs get a bridge, so `bridge-total` checks the generator
/// and not its refusals.
#[test]
fn bridges_generate() {
    let mut tally = std::collections::BTreeMap::new();
    for seed in 0..1000 {
        let bytes = seed_bytes(seed);
        let outcome = match generate(&mut Source::new(&bytes)) {
            Ok(Outcome::Unsupported(m)) => {
                let digits = |c: char| c.is_ascii_digit();
                format!("unsupported: {}", m.replace(digits, ""))
            }
            Ok(o) => format!("{o:?}"),
            Err(f) => panic!("bridge-total --seed {seed}\n{}", f.message),
        };
        *tally.entry(outcome).or_insert(0) += 1;
    }
    assert!(tally["Generated"] > 700, "{tally:#?}");
}

/// Most echo IRs run, under most of their profiles, so `runtime-echo`
/// checks values and not what a profile doesn't carry.
#[test]
fn values_echo() {
    let (mut ran, mut profiles) = (0, 0);
    for seed in 0..200 {
        let bytes = seed_bytes(seed);
        match runtime::run(&mut Source::new(&bytes)) {
            Ok(runtime::Outcome::Ran(n)) => {
                ran += 1;
                profiles += n;
            }
            Ok(runtime::Outcome::Skipped) => {}
            Ok(runtime::Outcome::NoNode) => return,
            Err(f) => panic!("runtime-echo --seed {seed}\n{}", f.message),
        }
    }
    assert!(
        ran > 180 && profiles > 500,
        "{ran} ran, under {profiles} profiles"
    );
}
