//! `ts-gen-fuzz [ORACLE...] [--seeds A..B] [--seed N] [--secs N]
//! [--keep-going] [--no-reduce] [--list] [--print syntax|valid]
//! [--close ISSUE[,ISSUE...]|all] [--stale]`
//!
//! Runs each oracle (all of them by default) over a range of seeds, and
//! prints each failure with its seed and its reduced input. `--secs` is the
//! time the oracles share, over any number of seeds unless `--seeds` bounds
//! them. `--keep-going` reports one failure of each kind instead of
//! stopping at the first.
//! `--print` writes the IR a generator makes of each seed instead.
//! `--close` closes the gaps of an issue (`gaps.rs`), so that their steps
//! aren't taken and the run shows whether the defect is still there, and
//! `--stale` does so for each gap in turn, for `--secs` each.
//!
//! `ts-gen-fuzz corpus [CORPUS...] [--stage STAGE[,STAGE...]] [--jobs N]
//! [--alone] [--close ISSUE[,ISSUE...]] [--list]`
//!
//! Takes each real corpus (all of them by default) through each stage of
//! the pipeline, and holds what the stages find wrong to the ledger of
//! `fuzz/corpus/ledger.txt`, which `BLESS=1` rewrites.

use std::collections::BTreeSet;
use std::process::ExitCode;
use std::time::{Duration, Instant};

use ts_gen_abi::text;
use ts_gen_fuzz::gen::{syntax, valid};
use ts_gen_fuzz::{corpus, gaps, oracle, run_seed, seed_bytes, Oracle, Source, ORACLES};

fn usage() -> ExitCode {
    eprintln!(
        "usage: ts-gen-fuzz [ORACLE...] [--seeds A..B] [--seed N] [--secs N] [--keep-going] [--no-reduce] [--list] [--print syntax|valid] [--close ISSUE[,ISSUE...]|all] [--stale]"
    );
    ExitCode::from(2)
}

fn main() -> ExitCode {
    let mut oracles: Vec<&Oracle> = Vec::new();
    let (mut from, mut to) = (0u64, 10_000u64);
    let mut secs = None;
    let (mut keep_going, mut shrink, mut ranged, mut stale) = (false, true, false, false);
    let mut print = None;
    let mut args = std::env::args().skip(1).peekable();
    if args.next_if(|arg| arg == "corpus").is_some() {
        return corpus::main(args);
    }
    while let Some(arg) = args.next() {
        let mut value = || args.next().and_then(|v| v.parse::<u64>().ok());
        match arg.as_str() {
            "--list" => {
                for o in ORACLES {
                    println!("{:16} {}", o.name, o.about);
                }
                return ExitCode::SUCCESS;
            }
            "--seed" => match value() {
                Some(n) => (from, to) = (n, n + 1),
                None => return usage(),
            },
            "--seeds" => {
                let range = args.next().unwrap_or_default();
                let bounds = range
                    .split_once("..")
                    .and_then(|(a, b)| Some((a.parse().ok()?, b.parse().ok()?)));
                ranged = true;
                match bounds {
                    Some(b) => (from, to) = b,
                    None => return usage(),
                }
            }
            "--secs" => match value() {
                Some(n) => secs = Some(Duration::from_secs(n)),
                None => return usage(),
            },
            "--print" => match args.next().as_deref() {
                Some("syntax") => print = Some(syntax::ir as fn(&mut Source) -> _),
                Some("valid") => print = Some(valid::ir),
                _ => return usage(),
            },
            "--close" => match gaps::close(&args.next().unwrap_or_default()) {
                Ok(closed) => closed.iter().for_each(|gap| eprintln!("closed: {gap}")),
                Err(e) => {
                    eprintln!("{e}");
                    return usage();
                }
            },
            "--stale" => stale = true,
            "--keep-going" => keep_going = true,
            "--no-reduce" => shrink = false,
            name => match oracle(name) {
                Some(o) => oracles.push(o),
                None => {
                    eprintln!("unknown oracle `{name}`; --list names them");
                    return usage();
                }
            },
        }
    }
    if let Some(generate) = print {
        for seed in from..to {
            let bytes = seed_bytes(seed);
            println!(
                "// seed {seed}\n{}",
                text::print(&generate(&mut Source::new(&bytes)))
            );
        }
        return ExitCode::SUCCESS;
    }
    if stale {
        std::panic::set_hook(Box::new(|_| {}));
        let each = secs.unwrap_or(Duration::from_secs(10));
        gaps::stale(each, |line| println!("{line}"));
        return ExitCode::SUCCESS;
    }
    if oracles.is_empty() {
        oracles = ORACLES.iter().collect();
    }
    // The time is shared between the oracles, over as many seeds as fit.
    let secs = secs.map(|s| s / oracles.len() as u32);
    if secs.is_some() && !ranged {
        to = u64::MAX;
    }
    // A panic is reported as a failure, with its input.
    std::panic::set_hook(Box::new(|_| {}));
    let mut failed = false;
    for o in oracles {
        let start = Instant::now();
        let mut kinds = BTreeSet::new();
        let mut ran = 0u64;
        for seed in from..to {
            if secs.is_some_and(|s| start.elapsed() >= s) {
                break;
            }
            ran += 1;
            let Err(f) = run_seed(o, seed, false) else {
                continue;
            };
            if !kinds.insert(f.kind()) {
                continue;
            }
            let f = match shrink {
                true => run_seed(o, seed, true).err().unwrap_or(f),
                false => f,
            };
            failed = true;
            println!(
                "FAIL {} --seed {seed}\n{}\n\n{}\n",
                o.name, f.message, f.input
            );
            if !keep_going {
                break;
            }
        }
        println!(
            "{}: {ran} seeds, {} failure kind(s), {:.1}s",
            o.name,
            kinds.len(),
            start.elapsed().as_secs_f32()
        );
    }
    match failed {
        true => ExitCode::FAILURE,
        false => ExitCode::SUCCESS,
    }
}
