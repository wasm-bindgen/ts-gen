//! The real corpora: declarations people wrote, taken through every stage.
//!
//! A generated case is small and of the shapes its generator knows. A
//! real declaration file is neither, so each corpus goes through the
//! producer, the layouts and the lowered JSON, the bridge and the Rust
//! generator, and each stage is held to what its oracle holds of a
//! generated case. Every gap of `gaps.rs` is closed for the run: nothing
//! is stepped around, and what a stage finds wrong is a failure.
//!
//! The failures known today are the lines of the [`ledger`], each under
//! its issue. The check passes when the stages find those and no other,
//! as many times, so a fix takes its lines out and a new failure needs
//! one.

pub(crate) mod ledger;
mod link;
mod shape;

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use ts_gen_abi::ir::Ir;
use ts_gen_abi::json::{self, Json};
use ts_gen_abi::profile::Profile;
use ts_gen_abi::resolve::libs_for;
use ts_gen_abi::text;

use crate::corpus::ledger::{Key, Ledger};
use crate::oracle::names::{field, string};
use crate::oracle::{downstream, front};
use crate::{caught, gaps};

const ROOT: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/..");

/// A set of real declarations: `.d.ts` files, or one IR.
pub struct Corpus {
    pub name: &'static str,
    pub about: &'static str,
    /// From the repository's root.
    inputs: &'static [&'static str],
    /// `--provides`: what the module gives JS, the IR's exports.
    provides: Option<&'static str>,
    /// The `.d.ts` files an IR was lowered from, by their directory and
    /// what their names start with.
    lowered_from: Option<(&'static str, &'static str)>,
}

pub const CORPORA: &[Corpus] = &[
    Corpus {
        name: "std",
        about: "std/std.tw, the JS standard library as a lib IR",
        inputs: &["std/std.tw"],
        provides: None,
        lowered_from: Some(("std/typescript-7.0.2", "lib.es")),
    },
    Corpus {
        name: "workers-types",
        about: "@cloudflare/workers-types",
        inputs: &["tests/fixtures/workers-types.d.ts"],
        provides: None,
        lowered_from: None,
    },
    Corpus {
        name: "worker",
        about: "a worker: its bindings and its handlers, beside workers-types",
        inputs: &["tests/fixtures/workers-types.d.ts", "fuzz/corpus/env.d.ts"],
        provides: Some("fuzz/corpus/provides.d.ts"),
        lowered_from: None,
    },
    Corpus {
        name: "dom",
        about: "TypeScript's lib.dom.d.ts",
        inputs: &["fuzz/corpus/typescript-7.0.2/lib.dom.d.ts"],
        provides: None,
        lowered_from: None,
    },
];

/// A stage of the pipeline a corpus goes through.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Stage {
    Lower,
    Shape,
    Json,
    Bridge,
    Rust,
}

impl Stage {
    pub const ALL: [Stage; 5] = [
        Stage::Lower,
        Stage::Shape,
        Stage::Json,
        Stage::Bridge,
        Stage::Rust,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Stage::Lower => "lower",
            Stage::Shape => "shape",
            Stage::Json => "json",
            Stage::Bridge => "bridge",
            Stage::Rust => "rust",
        }
    }

    pub fn about(self) -> &'static str {
        match self {
            Stage::Lower => "lowering doesn't panic, and the IR validates and reads back equal",
            Stage::Shape => {
                "no class extends itself, each name is an identifier, nothing is declared for no one, and a property is written as it's read"
            }
            Stage::Json => "every member has a layout, and the lowered JSON no error",
            Stage::Bridge => {
                "a language module written from each member's JSON links, and from all that do"
            }
            Stage::Rust => "the Rust generator doesn't panic, its output parses, and it skips nothing but for a listed reason",
        }
    }
}

/// How a `.d.ts` corpus is lowered: alone, as `ts-gen --ir` does, or
/// against `std`, as a language's bindings are; and with
/// `--strict-nullable` or not.
struct Lowering {
    config: &'static str,
    std: bool,
    strict: bool,
}

const LOWERINGS: [Lowering; 4] = [
    Lowering {
        config: "default",
        std: false,
        strict: false,
    },
    Lowering {
        config: "strict",
        std: false,
        strict: true,
    },
    Lowering {
        config: "with-std",
        std: true,
        strict: false,
    },
    Lowering {
        config: "with-std-strict",
        std: true,
        strict: true,
    },
];

/// An IR corpus has one lowering, its own.
const IR: &str = "ir";

/// The profiles: each preset, Kotlin's and Zena's.
const PROFILES: [(&str, &str); 5] = [
    ("gc", "all-gc"),
    ("linear", "all-linear"),
    ("host", "all-host"),
    ("kotlin", "all-host, results = single, throws = js"),
    ("zena", "all-gc, str = host"),
];

/// The Rust generator's configurations: by default, and with
/// `--experimental-generic-mono --fallible`.
const RUST: [(&str, bool); 2] = [("default", false), ("mono", true)];

/// The order the ledger lists corpora, stages and configurations in.
fn rank(name: &str) -> usize {
    let corpora = CORPORA.iter().map(|c| c.name);
    let stages = Stage::ALL.iter().map(|s| s.name());
    let lowerings = [IR].into_iter().chain(LOWERINGS.iter().map(|l| l.config));
    let profiles = PROFILES.iter().map(|(name, _)| *name);
    let rust = RUST.iter().map(|(name, _)| *name);
    let mut all = corpora
        .chain(stages)
        .chain(lowerings)
        .chain(profiles)
        .chain(rust);
    // A profile under `--strict-nullable` is after every plain one.
    let strict = |name: &str| Some(rank(name.strip_suffix("-strict")?).saturating_add(100));
    let at = all.position(|n| n == name);
    at.or_else(|| strict(name)).unwrap_or(usize::MAX)
}

/// One thing a stage found wrong.
struct Finding {
    stage: Stage,
    config: String,
    /// The member or the declaration, where it's of one.
    at: String,
    what: String,
    /// The stage's own words, for a failure the ledger doesn't have.
    detail: String,
}

/// A thread of `f`, with the stack a deep declaration takes.
pub(crate) fn spawn<'scope>(
    scope: &'scope std::thread::Scope<'scope, '_>,
    f: impl FnOnce() + Send + 'scope,
) {
    let thread = std::thread::Builder::new().stack_size(256 << 20);
    thread.spawn_scoped(scope, f).expect("a thread");
}

/// `f` of each item, on up to `jobs` threads, in the items' order.
fn each<T: Sync, R: Send>(jobs: usize, items: &[T], f: impl Fn(&T) -> R + Sync) -> Vec<R> {
    let next = AtomicUsize::new(0);
    let out: Mutex<Vec<(usize, R)>> = Mutex::new(Vec::new());
    let work = || {
        while let Some((i, item)) =
            Some(next.fetch_add(1, Ordering::Relaxed)).and_then(|i| Some((i, items.get(i)?)))
        {
            let r = f(item);
            out.lock().unwrap().push((i, r));
        }
    };
    std::thread::scope(|s| {
        for _ in 0..jobs.clamp(1, items.len().max(1)) {
            spawn(s, work);
        }
    });
    let mut out = out.into_inner().unwrap();
    out.sort_by_key(|(i, _)| *i);
    out.into_iter().map(|(_, r)| r).collect()
}

fn one_line(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// An IR a corpus lowers to, with the libs it's with.
struct Lowered {
    config: &'static str,
    std: bool,
    strict: bool,
    ir: Ir,
    libs: Vec<Ir>,
}

/// A substitution the ledger has for a stage that stops at its first
/// failure: a string literal of the input, read as another.
struct Isolation {
    from: String,
    to: String,
    configs: Vec<String>,
}

const ISOLATE: &str = "isolate ";

impl Isolation {
    fn signature(&self) -> String {
        format!("{ISOLATE}\"{}\" as \"{}\"", self.from, self.to)
    }

    fn parse(signature: &str) -> Option<(String, String)> {
        let rest = signature.strip_prefix(ISOLATE)?.strip_prefix('"')?;
        let (from, to) = rest.strip_suffix('"')?.split_once("\" as \"")?;
        Some((from.to_string(), to.to_string()))
    }
}

struct Run<'a> {
    jobs: usize,
    alone: bool,
    stages: Vec<Stage>,
    ledger: &'a Ledger,
    std: Ir,
    found: Vec<(&'static str, Finding)>,
    ran: Vec<(&'static str, Stage)>,
}

impl Run<'_> {
    fn runs(&self, stage: Stage) -> bool {
        self.stages.contains(&stage)
    }

    fn done(&mut self, corpus: &'static str, stage: Stage, took: Duration, note: String) {
        let count = self
            .found
            .iter()
            .filter(|(c, f)| *c == corpus && f.stage == stage);
        let note = match note.is_empty() {
            true => format!("{} found", count.count()),
            false => format!("{} found; {note}", count.count()),
        };
        eprintln!(
            "{corpus:14} {:7} {:6.1}s  {note}",
            stage.name(),
            took.as_secs_f32()
        );
        self.ran.push((corpus, stage));
    }

    fn find(
        &mut self,
        corpus: &'static str,
        stage: Stage,
        config: &str,
        at: &str,
        what: &str,
        detail: &str,
    ) {
        if !self.runs(stage) {
            return;
        }
        self.found.push((
            corpus,
            Finding {
                stage,
                config: config.to_string(),
                at: at.to_string(),
                what: one_line(what),
                detail: detail.to_string(),
            },
        ));
    }

    /// The producer, and what its IR is held to: the corpus's IR under
    /// each lowering.
    fn lower(&mut self, c: &'static Corpus) -> Vec<Lowered> {
        let start = Instant::now();
        let paths: Vec<PathBuf> = c
            .inputs
            .iter()
            .map(|i| PathBuf::from(ROOT).join(i))
            .collect();
        let mut source = shape::Source::default();
        let mut read = |path: &PathBuf| {
            let text = std::fs::read_to_string(path).unwrap_or_default();
            source.read(&text);
            text
        };
        let mut lowered = Vec::new();
        let ir_input = c.inputs.iter().any(|i| i.ends_with(".tw"));
        if ir_input {
            let src = read(&paths[0]);
            if let Some((dir, prefix)) = c.lowered_from {
                let dir = PathBuf::from(ROOT).join(dir);
                let files = std::fs::read_dir(&dir).into_iter().flatten().flatten();
                for file in files.filter(|f| f.file_name().to_string_lossy().starts_with(prefix)) {
                    read(&file.path());
                }
            }
            match text::parse(&src) {
                Ok(ir) => lowered.push(Lowered {
                    config: IR,
                    std: false,
                    strict: false,
                    ir,
                    libs: Vec::new(),
                }),
                Err(e) => {
                    let what = format!("the IR doesn't parse: {}", e.message);
                    self.find(c.name, Stage::Lower, IR, "", &what, &e.to_string());
                }
            }
        } else {
            paths.iter().for_each(|p| drop(read(p)));
            let provides = c.provides.map(|p| PathBuf::from(ROOT).join(p));
            provides.iter().for_each(|p| drop(read(p)));
            let all = |run: &mut Self, what: &str, detail: &str| {
                for l in &LOWERINGS {
                    run.find(c.name, Stage::Lower, l.config, "", what, detail);
                }
            };
            match caught(|| parse(&paths, provides.as_ref())) {
                Err(panic) => all(self, &format!("the parse panics: {panic}"), &panic),
                Ok(Err(e)) => all(self, &format!("the text doesn't parse: {e}"), &e),
                Ok(Ok(parsed)) => {
                    for e in &parsed.errors {
                        all(self, &format!("the text has an error: {e}"), e);
                    }
                    for l in &LOWERINGS {
                        let libs = match l.std {
                            true => vec![self.std.clone()],
                            false => Vec::new(),
                        };
                        let opts = ts_gen::lower::Options {
                            strict_nullable: l.strict,
                            with: libs.clone(),
                            provides: parsed.provides.clone(),
                            ..Default::default()
                        };
                        let lower =
                            || ts_gen::lower::lower_with(&parsed.module, &parsed.gctx, &opts);
                        match caught(lower) {
                            Ok(low) => lowered.push(Lowered {
                                config: l.config,
                                std: l.std,
                                strict: l.strict,
                                ir: low.ir,
                                libs,
                            }),
                            Err(panic) => {
                                let what = format!("the lowering panics: {panic}");
                                self.find(c.name, Stage::Lower, l.config, "", &what, &panic);
                            }
                        }
                    }
                }
            }
        }
        let unsound = each(self.jobs, &lowered, |l| {
            caught(|| front::unsound(&l.ir, &l.libs))
                .unwrap_or_else(|panic| vec![("the IR's checks panic", panic)])
        });
        for (l, unsound) in lowered.iter().zip(unsound) {
            for (what, error) in unsound {
                // A validation error is `line:col: message`, of the IR's text.
                let message = match error.split_once(": ") {
                    Some((at, message)) if at.chars().all(|c| c.is_ascii_digit() || c == ':') => {
                        message
                    }
                    _ => error.as_str(),
                };
                let what = match message.is_empty() {
                    true => what.to_string(),
                    false => format!("{what}: {message}"),
                };
                self.find(c.name, Stage::Lower, l.config, "", &what, &error);
            }
        }
        if self.runs(Stage::Lower) {
            self.done(
                c.name,
                Stage::Lower,
                start.elapsed(),
                format!("{} lowerings", lowered.len()),
            );
        }
        if self.runs(Stage::Shape) {
            let start = Instant::now();
            for l in &lowered {
                let libs: Vec<&Ir> = l.libs.iter().collect();
                match caught(|| shape::check(&l.ir, &libs, &source, l.strict)) {
                    Ok(wrong) => {
                        for (at, what) in wrong {
                            self.find(c.name, Stage::Shape, l.config, &at, &what, "");
                        }
                    }
                    Err(panic) => {
                        let what = format!("the check panics: {panic}");
                        self.find(c.name, Stage::Shape, l.config, "", &what, &panic);
                    }
                }
            }
            self.done(c.name, Stage::Shape, start.elapsed(), String::new());
        }
        lowered
    }

    /// The layouts and the lowered JSON, under each profile.
    fn json(&mut self, c: &'static Corpus, lowered: &[Lowered]) {
        let start = Instant::now();
        let mut cases = Vec::new();
        for l in lowered.iter().filter(|l| l.std || l.config == IR) {
            for (name, profile) in PROFILES {
                let config = match l.strict {
                    true => format!("{name}-strict"),
                    false => name.to_string(),
                };
                cases.push((l, config, Profile::parse(profile).expect("a profile")));
            }
        }
        let wrong = each(self.jobs, &cases, |(l, _, profile)| {
            caught(|| {
                let libs = libs_for(&l.ir, &l.libs).unwrap_or_default();
                let mut wrong: BTreeSet<(String, String)> = BTreeSet::new();
                wrong.extend(downstream::unlaid(&l.ir, &libs, profile));
                errors(&json::lower_with(&l.ir, &libs, profile), "", &mut wrong);
                wrong
            })
        });
        for ((_, config, _), wrong) in cases.iter().zip(wrong) {
            match wrong {
                Ok(wrong) => {
                    for (at, error) in wrong {
                        let what = format!("no layout: {error}");
                        self.find(c.name, Stage::Json, config, &at, &what, &error);
                    }
                }
                Err(panic) => {
                    let what = format!("the lowering to JSON panics: {panic}");
                    self.find(c.name, Stage::Json, config, "", &what, &panic);
                }
            }
        }
        self.done(
            c.name,
            Stage::Json,
            start.elapsed(),
            format!("{} lowerings", cases.len()),
        );
    }

    /// The bridge of a module written from the JSON, under each profile.
    fn bridge(&mut self, c: &'static Corpus, lowered: &[Lowered]) {
        let start = Instant::now();
        let Some(l) = lowered
            .iter()
            .find(|l| !l.strict && (l.std || l.config == IR))
        else {
            return self.done(c.name, Stage::Bridge, start.elapsed(), "no IR".into());
        };
        // The profiles at once: a part of each is on one thread.
        let jobs = self.jobs.div_ceil(PROFILES.len());
        let linked = each(PROFILES.len(), &PROFILES, |(_, profile)| {
            let profile = Profile::parse(profile).expect("a profile");
            caught(|| link::check(&l.ir, &l.libs, &profile, jobs, self.alone))
        });
        let (mut nodes, mut calls, mut limits) = (0, 0, 0);
        for ((name, _), linked) in PROFILES.iter().zip(linked) {
            match linked {
                Ok(linked) => {
                    nodes = linked.nodes;
                    calls += linked.calls;
                    limits += linked.limits;
                    for w in linked.wrong {
                        self.find(c.name, Stage::Bridge, name, &w.at, &w.what, &w.detail);
                    }
                }
                Err(panic) => {
                    let what = format!("the bridge panics: {panic}");
                    self.find(c.name, Stage::Bridge, name, "", &what, &panic);
                }
            }
        }
        let note = format!(
            "{nodes} nodes under each of {} profiles, {calls} bridges, {limits} past a profile's limit",
            PROFILES.len()
        );
        self.done(c.name, Stage::Bridge, start.elapsed(), note);
    }

    /// The substitutions the ledger has for the Rust generator on `c`.
    fn isolations(&self, c: &Corpus) -> Vec<Isolation> {
        let mut out: Vec<Isolation> = Vec::new();
        for key in self.ledger.entries.keys() {
            if key.corpus != c.name || key.stage != Stage::Rust.name() {
                continue;
            }
            let Some((from, to)) = Isolation::parse(&key.signature) else {
                continue;
            };
            match out.iter_mut().find(|i| i.from == from && i.to == to) {
                Some(i) => i.configs.push(key.config.clone()),
                None => out.push(Isolation {
                    from,
                    to,
                    configs: vec![key.config.clone()],
                }),
            }
        }
        out
    }

    fn corpus(&mut self, c: &'static Corpus) {
        let dts = !c.inputs.iter().any(|i| i.ends_with(".tw"));
        let isolations = self.isolations(c);
        // The Rust generator is beside the other stages, which wait on
        // one thread at a time.
        let rust = Mutex::new(None);
        std::thread::scope(|s| {
            if self.runs(Stage::Rust) && dts {
                spawn(s, || {
                    let start = Instant::now();
                    let found = generates(c, &isolations);
                    *rust.lock().unwrap() = Some((found, start.elapsed()));
                });
            }
            let lowered = self.lower(c);
            if self.runs(Stage::Json) {
                self.json(c, &lowered);
            }
            if self.runs(Stage::Bridge) {
                self.bridge(c, &lowered);
            }
        });
        if let Some((found, took)) = rust.into_inner().unwrap() {
            for (config, what, detail) in found {
                self.find(c.name, Stage::Rust, config, "", &what, &detail);
            }
            self.done(c.name, Stage::Rust, took, "beside the other stages".into());
        }
    }
}

/// What the Rust generator makes of the files of `paths`, or its panic.
fn generated(paths: &[PathBuf], mono: bool) -> Result<Result<front::Generated, String>, String> {
    caught(|| {
        let (module, gctx) = ts_gen::parse(paths, None).map_err(|e| e.to_string())?;
        front::generated(&module, &gctx, mono)
    })
}

/// The Rust generator on `c`, under each of its configurations: what it
/// finds, each with its configuration and the generator's words.
///
/// The generator stops at its first panic. Where the ledger has
/// substitutions for a configuration, the input with them made is
/// generated too, and is what the rest of the stage reads once the
/// input as it is has panicked: every other member is still held.
fn generates(c: &Corpus, isolations: &[Isolation]) -> Vec<(&'static str, String, String)> {
    let paths: Vec<PathBuf> = c
        .inputs
        .iter()
        .map(|i| PathBuf::from(ROOT).join(i))
        .collect();
    let own = |config: &str| -> Vec<&Isolation> {
        let has = |i: &&Isolation| i.configs.iter().any(|c| c == config);
        isolations.iter().filter(has).collect()
    };
    let mut runs = Vec::new();
    for (config, mono) in RUST {
        runs.push((config, mono, false));
        if !own(config).is_empty() {
            runs.push((config, mono, true));
        }
    }
    let ran = each(runs.len(), &runs, |(config, mono, isolated)| {
        if !isolated {
            return (generated(&paths, *mono), Vec::new());
        }
        let dir = format!("ts-gen-fuzz-{}-{}-{config}", std::process::id(), c.name);
        let dir = std::env::temp_dir().join(dir);
        let _ = std::fs::create_dir_all(&dir);
        let own = own(config);
        let mut made = vec![0; own.len()];
        let mut isolated = Vec::new();
        for path in &paths {
            let mut text = std::fs::read_to_string(path).unwrap_or_default();
            for (i, made) in own.iter().zip(&mut made) {
                let (from, to) = (format!("\"{}\"", i.from), format!("\"{}\"", i.to));
                *made += text.matches(&from).count();
                text = text.replace(&from, &to);
            }
            let to = dir.join(path.file_name().unwrap_or_default());
            let _ = std::fs::write(&to, text);
            isolated.push(to);
        }
        let generated = generated(&isolated, *mono);
        let _ = std::fs::remove_dir_all(&dir);
        let made = own.iter().zip(made);
        (
            generated,
            made.map(|(i, made)| (i.signature(), made)).collect(),
        )
    });
    let mut found = Vec::new();
    let mut ran = runs.iter().zip(ran).peekable();
    while let Some(((config, _, _), (mut generated, _))) = ran.next() {
        let mut find = |what: String, detail: String| found.push((*config, what, detail));
        let isolated = ran.next_if(|((other, _, isolated), _)| other == config && *isolated);
        if let Err(panic) = &generated {
            find(format!("the generator panics: {panic}"), panic.clone());
            if let Some((_, (rest, made))) = isolated {
                for (signature, made) in made {
                    (0..made).for_each(|_| find(signature.clone(), String::new()));
                }
                if let Err(panic) = &rest {
                    find(
                        format!("the generator panics, isolated: {panic}"),
                        panic.clone(),
                    );
                }
                generated = rest;
            }
        }
        match generated {
            Err(_) => {}
            Ok(Err(e)) => find(format!("the generator fails: {e}"), e),
            Ok(Ok(g)) => {
                if let Err(e) = syn::parse_file(&g.rust) {
                    find(format!("the Rust doesn't parse: {e}"), e.to_string());
                }
                front::skipped(&g.warnings).for_each(|w| find(w.clone(), String::new()));
            }
        }
    }
    found
}

/// The parse of a `.d.ts` corpus, with what it provides.
struct Parsed {
    module: ts_gen::ir::Module,
    gctx: ts_gen::context::GlobalContext,
    provides: ts_gen::provides::Provides,
    errors: Vec<String>,
}

fn parse(paths: &[PathBuf], provides: Option<&PathBuf>) -> Result<Parsed, String> {
    use ts_gen::util::diagnostics::DiagnosticLevel;
    let (module, mut gctx) = ts_gen::parse(paths, None).map_err(|e| e.to_string())?;
    let provides = match provides {
        Some(path) => ts_gen::provides::resolve(&path.to_string_lossy(), &module, &mut gctx)
            .map_err(|e| e.to_string())?,
        None => Default::default(),
    };
    let errors = gctx.diagnostics.diagnostics.iter();
    let errors = errors
        .filter(|d| d.level == DiagnosticLevel::Error)
        .map(|d| d.message.clone())
        .collect();
    Ok(Parsed {
        module,
        gctx,
        provides,
        errors,
    })
}

/// Each `"error"` of the lowered JSON, by the member or the declaration
/// it's in.
fn errors(j: &Json, owner: &str, out: &mut BTreeSet<(String, String)>) {
    match j {
        Json::Arr(xs) => xs.iter().for_each(|x| errors(x, owner, out)),
        Json::Obj(fields) => {
            let own = string(j, "key").or(string(j, "path"));
            let owner = match (own, owner.is_empty()) {
                (Some(own), _) => own,
                (None, true) => string(j, "ty").unwrap_or_default(),
                (None, false) => owner,
            };
            if let Some(Json::Str(e)) = field(j, "error") {
                out.insert((owner.to_string(), e.clone()));
            }
            fields.iter().for_each(|(_, v)| errors(v, owner, out));
        }
        _ => {}
    }
}

fn usage() -> ExitCode {
    eprintln!(
        "usage: ts-gen-fuzz corpus [CORPUS...] [--stage STAGE[,STAGE...]] [--jobs N] [--alone] [--close ISSUE[,ISSUE...]] [--list]\n       BLESS=1 rewrites fuzz/corpus/ledger.txt"
    );
    ExitCode::from(2)
}

/// `ts-gen-fuzz corpus`: takes each corpus through each stage, and holds
/// what the stages find to the ledger.
pub fn main(args: impl Iterator<Item = String>) -> ExitCode {
    let mut corpora: Vec<&'static Corpus> = Vec::new();
    let mut stages: Vec<Stage> = Vec::new();
    let mut jobs = std::thread::available_parallelism().map_or(4, |n| n.get());
    let (mut alone, mut closed) = (false, false);
    let mut args = args;
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--list" => {
                for c in CORPORA {
                    println!("{:14} {}", c.name, c.about);
                }
                for s in Stage::ALL {
                    println!("{:14} {}", s.name(), s.about());
                }
                return ExitCode::SUCCESS;
            }
            "--stage" => {
                for name in args.next().unwrap_or_default().split(',') {
                    match Stage::ALL.iter().find(|s| s.name() == name) {
                        Some(s) => stages.push(*s),
                        None => {
                            eprintln!("unknown stage `{name}`; --list names them");
                            return usage();
                        }
                    }
                }
            }
            "--jobs" => match args.next().and_then(|n| n.parse().ok()) {
                Some(n) => jobs = n,
                None => return usage(),
            },
            "--alone" => alone = true,
            "--close" => match gaps::close(&args.next().unwrap_or_default()) {
                Ok(gaps) => {
                    closed = true;
                    gaps.iter().for_each(|gap| eprintln!("closed: {gap}"));
                }
                Err(e) => {
                    eprintln!("{e}");
                    return usage();
                }
            },
            name => match CORPORA.iter().find(|c| c.name == name) {
                Some(c) => corpora.push(c),
                None => {
                    eprintln!("unknown corpus `{name}`; --list names them");
                    return usage();
                }
            },
        }
    }
    if corpora.is_empty() {
        corpora = CORPORA.iter().collect();
    }
    if stages.is_empty() {
        stages = Stage::ALL.to_vec();
    }
    // With `--close`, only those gaps: what is found is what their
    // issues alone account for, and isn't held to the ledger.
    let partial = closed;
    if !closed {
        gaps::close("all").expect("the gaps");
    }
    // A panic is a failure of its stage.
    std::panic::set_hook(Box::new(|_| {}));

    let read = |path: &str| std::fs::read_to_string(path).map_err(|e| format!("{path}: {e}"));
    let ledger = read(ledger::LEDGER).and_then(|text| Ledger::parse(&text));
    let table = read(ledger::ISSUES).and_then(|text| ledger::table(&text));
    let (ledger, table) = match (ledger, table) {
        (Ok(ledger), Ok(table)) => (ledger, table),
        (ledger, table) => {
            for e in [ledger.err(), table.err().map(|e| e.to_string())]
                .into_iter()
                .flatten()
            {
                eprintln!("{e}");
            }
            return ExitCode::FAILURE;
        }
    };
    let start = Instant::now();
    let mut run = Run {
        jobs,
        alone,
        stages,
        ledger: &ledger,
        std: text::parse(ts_gen::STD_IR).expect("std/std.tw parses"),
        found: Vec::new(),
        ran: Vec::new(),
    };
    for c in corpora {
        run.corpus(c);
    }
    eprintln!("{:.1}s, on {jobs} threads", start.elapsed().as_secs_f32());

    let mut found: BTreeMap<Key, usize> = BTreeMap::new();
    let mut details: BTreeMap<Key, String> = BTreeMap::new();
    for (corpus, f) in &run.found {
        let key = Key {
            corpus: corpus.to_string(),
            stage: f.stage.name().to_string(),
            config: f.config.clone(),
            signature: match f.at.is_empty() {
                true => f.what.clone(),
                false => format!("{}: {}", f.at, f.what),
            },
        };
        *found.entry(key.clone()).or_default() += 1;
        details.entry(key).or_insert_with(|| f.detail.clone());
    }
    let ran = |key: &Key| {
        let ran =
            |(corpus, stage): &(&str, Stage)| *corpus == key.corpus && stage.name() == key.stage;
        run.ran.iter().any(ran)
    };
    let line = |key: &Key, issues: &[String], count: usize| {
        format!(
            "  {} {} {} {} {count} {}",
            ledger::spelled(issues),
            key.corpus,
            key.stage,
            key.config,
            key.signature
        )
    };
    if partial {
        for (key, count) in &found {
            println!("{}", line(key, &[], *count));
        }
        return ExitCode::SUCCESS;
    }
    if std::env::var_os("BLESS").is_some() {
        let blessed = ledger.blessed(&found, &ran);
        if let Err(e) = std::fs::write(ledger::LEDGER, blessed.print(&rank)) {
            eprintln!("{}: {e}", ledger::LEDGER);
            return ExitCode::FAILURE;
        }
        let unsound = blessed.unsound(&table, &gaps::tracked);
        eprintln!(
            "wrote {}: {} failures",
            ledger::LEDGER,
            blessed.entries.len()
        );
        unsound.iter().for_each(|e| println!("{e}"));
        return match unsound.is_empty() {
            true => ExitCode::SUCCESS,
            false => ExitCode::FAILURE,
        };
    }
    let unsound = ledger.unsound(&table, &gaps::tracked);
    let d = ledger.differs(&found, &ran);
    if unsound.is_empty() && d.is_empty() {
        let issues: BTreeSet<&String> = ledger.entries.values().flat_map(|k| &k.issues).collect();
        println!(
            "the corpora hold to the ledger: {} known failures, of {} issues",
            found.values().sum::<usize>(),
            issues.len()
        );
        let to_file: Vec<&str> = ledger.to_file().into_iter().collect();
        if !to_file.is_empty() {
            println!("with no issue yet, to file: {}", to_file.join(", "));
        }
        return ExitCode::SUCCESS;
    }
    unsound.iter().for_each(|e| println!("{e}"));
    if !d.unexpected.is_empty() {
        println!("\nfound, and not in the ledger: a new failure, to fix or to add under its issue");
        for (key, count) in &d.unexpected {
            println!("{}", line(key, &[], *count));
            for detail in details[key].lines().take(6) {
                println!("      {detail}");
            }
        }
    }
    if !d.gone.is_empty() {
        println!("\nin the ledger, and not found: fixed, so its line goes");
        for (key, known) in &d.gone {
            println!("{}", line(key, &known.issues, known.count));
        }
    }
    if !d.counted.is_empty() {
        println!("\nfound another number of times than the ledger has");
        for (key, known, count) in &d.counted {
            println!("{}, found {count}", line(key, &known.issues, known.count));
        }
    }
    println!(
        "\nthe corpora differ from {}: BLESS=1 rewrites it, with `?` for an issue to name",
        ledger::LEDGER
    );
    ExitCode::FAILURE
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The ledger as it's checked in reads, names a corpus, a stage and
    /// a configuration there is on every line, and an issue that a gap
    /// or the table has. What the stages find is `just corpus`'s to say.
    #[test]
    fn the_ledger_names_what_there_is() {
        let ledger = Ledger::parse(&std::fs::read_to_string(ledger::LEDGER).unwrap()).unwrap();
        let table = ledger::table(&std::fs::read_to_string(ledger::ISSUES).unwrap()).unwrap();
        assert_eq!(ledger.unsound(&table, &gaps::tracked), [""; 0]);
        for key in ledger.entries.keys() {
            for name in [&key.corpus, &key.stage, &key.config] {
                assert_ne!(rank(name), usize::MAX, "`{name}` of {key:?}");
            }
        }
        let text = ledger.print(&rank);
        assert_eq!(Ledger::parse(&text).unwrap(), ledger);
    }
}
