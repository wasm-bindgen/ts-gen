//! A fuzzer for the ts-gen IR.
//!
//! The IR's pipeline is a chain of stages, and each should be total on what
//! the one before accepts. A generator ([`gen`]) writes IRs from a
//! [`Source`] of bytes, and an [`Oracle`] checks one arrow of the chain on
//! each. A case is a function of its bytes, so a seed replays it and
//! [`reduce`] shrinks it. What they step around, a defect that isn't
//! fixed yet, is in [`gaps`] and nowhere else.

pub mod gaps;
pub mod gen;
pub mod lang;
pub mod node;
pub mod oracle;
pub mod reduce;
pub mod source;

use std::cell::RefCell;
use std::panic::{self, AssertUnwindSafe};

pub use source::{seed_bytes, Source};

/// What an oracle found wrong, with the input that shows it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Failure {
    pub message: String,
    pub input: String,
}

impl Failure {
    pub fn new(message: impl Into<String>, input: impl Into<String>) -> Failure {
        Failure {
            message: message.into(),
            input: input.into(),
        }
    }

    /// What tells this failure from another: its first lines, without the
    /// positions in them.
    pub fn kind(&self) -> String {
        let head: Vec<&str> = self.message.lines().take(3).collect();
        head.join("\n")
            .chars()
            .filter(|c| !c.is_ascii_digit())
            .collect()
    }
}

pub struct Oracle {
    pub name: &'static str,
    pub about: &'static str,
    pub check: fn(&mut Source) -> Result<(), Failure>,
    /// How many times a case of the text oracles one case costs, which
    /// the smoke test divides its range by.
    pub cost: u64,
}

pub const ORACLES: &[Oracle] = &[
    oracle::front::LOWER,
    oracle::front::SIBLINGS,
    oracle::front::RUST,
    oracle::front::RUST_SIBLINGS,
    oracle::gates::GATES,
    oracle::text::ROUNDTRIP,
    oracle::text::REPARSE,
    oracle::validate::TOTAL,
    oracle::validate::ACCEPTS,
    oracle::validate::REJECTS,
    oracle::downstream::LAYOUT,
    oracle::downstream::BRIDGE,
    oracle::names::NAMES,
    oracle::metamorphic::ORDER,
    oracle::metamorphic::ALIAS,
    oracle::metamorphic::LIBS,
    oracle::metamorphic::FEATURES,
    oracle::mono::MONO,
    oracle::metamorphic::SPELLING,
    oracle::runtime::ECHO,
    oracle::growth::GROWTH,
    oracle::matrix::MATRIX,
];

/// The oracles that don't hold yet, which a run names to take: no run of
/// every oracle does.
pub const OPEN: &[Oracle] = &[oracle::growth::EXTEND];

pub fn oracle(name: &str) -> Option<&'static Oracle> {
    ORACLES.iter().chain(OPEN).find(|o| o.name == name)
}

thread_local! {
    static STAGED: RefCell<String> = const { RefCell::new(String::new()) };
}

/// Records the input about to be checked, for the report of a panic.
pub fn stage(input: &str) {
    STAGED.with(|s| {
        let mut s = s.borrow_mut();
        s.clear();
        s.push_str(input);
    });
}

/// What `f` gives, or the message it panicked with.
fn caught<T>(f: impl FnOnce() -> T) -> Result<T, String> {
    panic::catch_unwind(AssertUnwindSafe(f)).map_err(|payload| {
        payload
            .downcast_ref::<&str>()
            .map(|s| s.to_string())
            .or_else(|| payload.downcast_ref::<String>().cloned())
            .unwrap_or_else(|| "a panic".into())
    })
}

/// Runs `oracle` on the case `bytes` name. A panic is a failure.
pub fn run(oracle: &Oracle, bytes: &[u8]) -> Result<(), Failure> {
    stage("");
    let mut src = Source::new(bytes);
    match caught(|| (oracle.check)(&mut src)) {
        Ok(r) => r,
        Err(what) => Err(Failure::new(
            format!("panic: {what}"),
            STAGED.with(|s| s.borrow().clone()),
        )),
    }
}

/// Runs `oracle` on seed `seed`, reducing a failure to a smaller case of
/// the same kind.
pub fn run_seed(oracle: &Oracle, seed: u64, shrink: bool) -> Result<(), Failure> {
    let bytes = seed_bytes(seed);
    let failure = match run(oracle, &bytes) {
        Ok(()) => return Ok(()),
        Err(f) => f,
    };
    if !shrink {
        return Err(failure);
    }
    let kind = failure.kind();
    let small = reduce::reduce(
        &bytes,
        |b| matches!(run(oracle, b), Err(f) if f.kind() == kind),
    );
    Err(run(oracle, &small).err().unwrap_or(failure))
}
