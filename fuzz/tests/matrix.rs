//! The reach matrix (`gen::matrix`) over a covering sample: every member
//! under every holder and inst, where `reach-matrix` draws one case of a
//! seed. It is a quarter of a million lowerings, so it is ignored, and
//! run by name:
//! `cargo test --profile fuzz -p ts-gen-fuzz --test matrix -- --ignored`.
//! `MATRIX_COMBOS` widens the sample, to the whole matrix at 48.

use std::collections::{BTreeMap, BTreeSet};
use std::panic::catch_unwind;
use std::sync::atomic::{AtomicUsize, Ordering};

use ts_gen_fuzz::gen::matrix::{build, case, Case, BASES, BOUNDS, HOLDERS, INSTS, MEMBERS};
use ts_gen_fuzz::oracle::matrix::{check, control, drawn, Kind, Verdict};
use ts_gen_fuzz::{seed_bytes, Source};

#[test]
fn texts_are_built() {
    assert_eq!(
        build("cls", "rec", "const", "get", "getState").unwrap(),
        r#"interface Ev { type: string }
interface Settings { depth: number; label: string }
declare class Store<T extends Record<string, unknown>> {
  get<K extends keyof T>(key: K): T[K];
  getState(): T;
}
declare const s: Store<Settings>;
"#
    );
    // A module declares nothing: each `declare` of the text is dropped,
    // a member's declarations too.
    assert_eq!(
        build("ns", "basedef", "module", "getpeer", "ctx_class").unwrap(),
        r#"declare module "lib" {
interface Ev { type: string }
interface Base { depth: number }
interface Settings extends Base { label: string }
interface Keyed<X extends Record<string, unknown>> { at<K extends keyof X>(key: K): X[K] }
class Context<C> { state: C; }
namespace lib {
 class Store<T extends Base = Settings> {
  get<K extends keyof T>(key: K): T[K];
  readonly keyed: Keyed<T>;
  ctx: Context<T>;
 }
}
export const s: lib.Store<Settings>;
}
"#
    );
    assert_eq!(
        build("alias", "base", "ext", "on", "inline_union").unwrap(),
        r#"interface Ev { type: string }
interface Base { depth: number }
interface Settings extends Base { label: string }
type Store<T extends Base> = {
  on<K extends keyof T>(type: K, listener: (e: T[K]) => void): void;
  opts(o: { init: T | (() => T) }): void;
};
interface App extends Store<Settings> {}
declare const app: App;
"#
    );
    for none in [
        "iface.rec.const.get.ctor",
        "inner.rec.const.get.ctor",
        "cls.rec.const.get.call_sig_ret",
        "ns.rec.const.get.call_sig_param",
        "cls.rec.default.get.ctl",
        "cls.rec.impl.get.ctl",
    ] {
        let case = Case::named(none).unwrap();
        assert_eq!(case.text(), None, "{none}");
    }
    let whole = "iface.recdef.default.get.call_sig_ret";
    assert!(Case::named(whole).unwrap().text().is_some());
}

/// Seeds draw every choice of each table, so a run of `reach-matrix`
/// leaves out no holder, inst or member.
#[test]
fn seeds_draw_every_choice() {
    let mut drawn = BTreeSet::new();
    for seed in 0..20_000 {
        let bytes = seed_bytes(seed);
        let case = case(&mut Source::new(&bytes));
        let choices = [case.holder, case.bound, case.inst, case.base, case.member];
        drawn.extend(choices.into_iter().enumerate());
    }
    let tables = [HOLDERS.len(), BOUNDS.len(), INSTS.len(), BASES.len()];
    let choices: usize = tables.iter().sum();
    assert_eq!(drawn.len(), choices + MEMBERS.len());
}

/// The seeds `tests/smoke.rs` runs `reach-matrix` over, and how many of
/// them draw a case that says something, at the least: 620 do, and a
/// table with one more choice moves a few.
const SEEDS: u64 = 625;
const SEEDS_HELD: usize = 610;

/// `reach-matrix` passes a seed whose cases are all skipped, so it holds
/// of nothing once the controls stop reducing `Settings`: nearly every
/// seed draws a case under a control that does.
#[test]
fn seeds_draw_a_control_that_reduces() {
    let held = |seed: &u64| {
        let bytes = seed_bytes(*seed);
        matches!(drawn(&mut Source::new(&bytes)), Verdict::Held)
    };
    let held = (0..SEEDS).filter(held).count();
    assert!(
        held >= SEEDS_HELD,
        "{held} of {SEEDS} seeds of `reach-matrix` draw a case whose control \
         reduces `Settings`, under the {SEEDS_HELD} that do at the least: the \
         others pass unchecked, so the oracle says less than it did"
    );
}

/// `f` of each of `items`, in their order, run on every core.
fn each<T: Sync, R: Send>(items: &[T], f: impl Fn(&T) -> R + Sync) -> Vec<R> {
    let next = AtomicUsize::new(0);
    let work = || {
        let mut done = Vec::new();
        loop {
            let at = next.fetch_add(1, Ordering::Relaxed);
            match items.get(at) {
                Some(item) => done.push((at, f(item))),
                None => return done,
            }
        }
    };
    let threads = std::thread::available_parallelism().map_or(1, |n| n.get());
    let mut done: Vec<(usize, R)> = std::thread::scope(|s| {
        let workers: Vec<_> = (0..threads).map(|_| s.spawn(work)).collect();
        let done = workers.into_iter().flat_map(|w| w.join().unwrap());
        done.collect()
    });
    done.sort_by_key(|(at, _)| *at);
    done.into_iter().map(|(_, r)| r).collect()
}

/// How many contexts of a holder and an inst are run.
fn combos() -> usize {
    std::env::var("MATRIX_COMBOS")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(2)
}

const PANIC: &str = "the lowering panics";

/// How many of the matrix's controls reduce `Settings`: no fewer do, as
/// a choice added to a table adds controls and takes none.
const REDUCING: usize = 16005;

/// Whether the control of `case` reduces `Settings`, or what it fails as.
fn reduces(case: &Case) -> Result<bool, &'static str> {
    match catch_unwind(|| control(case)) {
        Ok(Ok(reduced)) => Ok(reduced),
        Ok(Err(_)) => Err(Kind::Invalid.what()),
        Err(_) => Err(PANIC),
    }
}

/// What `case` fails as, if it does.
fn fails(case: &Case) -> Option<&'static str> {
    match catch_unwind(|| check(case)) {
        Ok(Verdict::Failed(kind, _)) => Some(kind.what()),
        Ok(Verdict::Skipped | Verdict::Held) => None,
        Err(_) => Some(PANIC),
    }
}

/// Every member, in `MATRIX_COMBOS` contexts (two) of each holder and
/// inst. With the `n` bounds and bases whose control reduces `Settings`
/// in the order of their tables, and `p` the index of the holder and
/// inst among all of them, they are the ones at `p + k * n /
/// MATRIX_COMBOS`, modulo `n`. A failure lists each member that fails,
/// by what it fails as, with how many of its cases do and the id of one.
#[test]
#[ignore = "a quarter of a million lowerings"]
fn members_hold_in_every_holder() {
    let per = BOUNDS.len() * BASES.len();
    let mut controls = Vec::new();
    for holder in 0..HOLDERS.len() {
        for inst in 0..INSTS.len() {
            controls.extend((0..per).map(|at| Case {
                holder,
                bound: at / BASES.len(),
                inst,
                base: at % BASES.len(),
                member: 0,
            }));
        }
    }
    let reduce = each(&controls, reduces);
    let reducing = reduce.iter().filter(|r| **r == Ok(true)).count();

    let mut failures: Vec<(Case, &'static str)> = Vec::new();
    let mut cases = Vec::new();
    let mut contexts = 0;
    let pairs = controls.chunks(per).zip(reduce.chunks(per));
    for (p, (pair, reduce)) in pairs.enumerate() {
        let mut reduced = Vec::new();
        for (control, reduces) in pair.iter().zip(reduce) {
            match reduces {
                Ok(true) => reduced.push(control),
                Ok(false) => {}
                Err(what) => failures.push((*control, what)),
            }
        }
        let n = reduced.len();
        let take = combos().min(n);
        contexts += take;
        for k in 0..take {
            let context = reduced[(p + k * n / take) % n];
            let members = (1..MEMBERS.len()).map(|member| Case { member, ..*context });
            cases.extend(members.filter(|c| c.text().is_some()));
        }
    }
    let found = each(&cases, fails);
    failures.extend(cases.iter().zip(found).filter_map(|(c, f)| Some((*c, f?))));

    let mut kinds: BTreeMap<&str, BTreeMap<&str, (usize, String)>> = BTreeMap::new();
    for (case, what) in &failures {
        let members = kinds.entry(what).or_default();
        let member = members.entry(case.member().name).or_default();
        member.0 += 1;
        if member.0 == 1 {
            member.1 = case.id();
        }
    }
    let mut report = Vec::new();
    for (what, members) in &kinds {
        let count: usize = members.values().map(|m| m.0).sum();
        report.push(format!(
            "\n{what}: {} members, {count} cases",
            members.len()
        ));
        let lines = members
            .iter()
            .map(|(member, (count, id))| format!("  {member}\t{count}\t{id}"));
        report.extend(lines);
    }
    assert!(
        failures.is_empty(),
        "{} of {} cases fail, in {contexts} contexts\n{}",
        failures.len(),
        cases.len(),
        report.join("\n")
    );
    assert!(
        reducing >= REDUCING,
        "{reducing} of the {} controls reduce `Settings` to a `type interface`, \
         under the {REDUCING} that did: a case is held to nothing where its \
         control leaves `Settings` whole, so the matrix says less than it did",
        controls.len()
    );
}
