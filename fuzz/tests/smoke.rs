//! Every oracle holds over a fixed range of seeds, so a regression in a
//! stage, or in a generator, fails here with the seed that replays it:
//! `cargo run -p ts-gen-fuzz -- <oracle> --seed <n>`. `FUZZ_SEEDS` widens
//! the range.

use ts_gen_abi::text;
use ts_gen_fuzz::gen::syntax;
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
        for seed in 0..seeds() {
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

/// The generator reaches every construct of the model, so no production of
/// the grammar goes unchecked.
#[test]
fn syntax_covers_the_model() {
    let mut seen = String::new();
    for seed in 0..500 {
        let bytes = seed_bytes(seed);
        seen.push_str(&format!("{:?}", syntax::ir(&mut Source::new(&bytes))));
    }
    let words: std::collections::HashSet<&str> =
        seen.split(|c: char| !c.is_alphanumeric()).collect();
    let missing: Vec<&&str> = CONSTRUCTS.iter().filter(|c| !words.contains(**c)).collect();
    assert!(missing.is_empty(), "never generated: {missing:?}");
}
