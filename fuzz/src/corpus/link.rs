//! `names-link` over a real IR: a language module written from the lowered
//! JSON alone links, one member at a time, so that every member the
//! bridge refuses is counted, and then all that link at once.
//!
//! A module is of one top-level node of the JSON: a member, a
//! declaration, or a recursive type. The bridge reads the whole IR for
//! each module it's given, so nodes are linked several to a module, and a
//! module that doesn't link is split until the node that doesn't is alone.
//! Nodes share a module only where they name the same exports: a node
//! then has no trampoline in company that it lacks alone, and links in
//! the one as in the other.

use std::collections::{BTreeMap, HashMap};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;

use ts_gen_abi::ir::Ir;
use ts_gen_abi::json::{self, Json};
use ts_gen_abi::profile::Profile;
use ts_gen_abi::protocol;
use ts_gen_abi::resolve::libs_for;

use crate::oracle::downstream::Outcome;
use crate::oracle::names::{field, holds, string, Named, Sig};

/// How many nodes share a module: of those that hold a function type,
/// whose trampoline the bridge may ask for without saying of which node,
/// and of the rest.
const WITH_FUNCTIONS: usize = 64;
const PLAIN: usize = 512;

struct Node<'j> {
    json: &'j Json,
    /// Its path in the JSON, which each of its imports is given at.
    at: String,
    label: String,
    /// The names it has the language export, and whether it holds a
    /// function type.
    exports: String,
    function: bool,
}

/// One thing wrong: the node, what it's about, and the bridge's words.
pub(crate) struct Wrong {
    pub(crate) at: String,
    pub(crate) what: String,
    pub(crate) detail: String,
}

#[derive(Default)]
pub(crate) struct Linked {
    pub(crate) wrong: Vec<Wrong>,
    pub(crate) nodes: usize,
    /// The nodes past what the profile carries.
    pub(crate) limits: usize,
    /// How many times the bridge was asked for.
    pub(crate) calls: usize,
}

enum Fared {
    Links,
    Limit,
    Fails(String, String),
}

/// A set being linked, until it drops: a worker that unwinds still
/// lets the others finish.
struct Busy<'a>(&'a AtomicUsize);

impl Drop for Busy<'_> {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

struct Linker<'a, 'j> {
    ir: &'a Ir,
    libs: &'a [Ir],
    profile: &'a Profile,
    nodes: Vec<Node<'j>>,
    by_at: HashMap<String, usize>,
    /// The IR's exports, which the bridge asks of every module, and
    /// whether they link. Where they don't, a module is its imports alone.
    always: Vec<(&'j Json, String)>,
    carry: bool,
    /// The type of each import the JSON only names, as the bridge
    /// reported it of a module that linked.
    known: Mutex<HashMap<(String, String), Sig>>,
    calls: AtomicUsize,
}

fn list<'j>(j: &'j Json, key: &str) -> &'j [Json] {
    match field(j, key) {
        Some(Json::Arr(xs)) => xs,
        _ => &[],
    }
}

fn label(j: &Json) -> String {
    if let Some(key) = string(j, "key") {
        return match string(j, "module") {
            Some(module) if module != protocol::GLOBAL => format!("\"{module}\" {key}"),
            _ => key.to_string(),
        };
    }
    let name = string(j, "path").or(string(j, "ty")).unwrap_or("?");
    match (string(j, "kind"), string(j, "module")) {
        (Some(kind), Some(module)) => format!("{kind} \"{module}\".{name}"),
        (Some(kind), None) => format!("{kind} {name}"),
        (None, _) => format!("the recursive type {name}"),
    }
}

impl<'a, 'j> Linker<'a, 'j> {
    fn module(&self, set: &[usize]) -> Named {
        let mut named = Named::of(self.profile);
        named.imports_only = !self.carry && !self.always.is_empty();
        if self.carry {
            for (j, at) in &self.always {
                named.walk(j, at);
            }
        }
        for &n in set {
            named.walk(self.nodes[n].json, &self.nodes[n].at);
        }
        named.rename(self.profile);
        let known = self.known.lock().unwrap();
        named.retype(|module, name| known.get(&(module.to_string(), name.to_string())).cloned());
        named
    }

    /// How the module of `set` fares, and the node of `set` the bridge's
    /// error is about, where it says.
    fn link(&self, mut named: Named) -> (Fared, Option<usize>) {
        let linked = named.link(
            self.ir,
            self.libs,
            self.profile,
            "written from the lowered JSON",
        );
        self.calls.fetch_add(named.rounds, Ordering::Relaxed);
        match linked {
            Ok(Outcome::Generated) => {
                let mut known = self.known.lock().unwrap();
                for (module, name, sig) in named.named_only() {
                    known.insert((module.to_string(), name.to_string()), sig.clone());
                }
                (Fared::Links, None)
            }
            Ok(Outcome::Limit | Outcome::Unsupported(_)) => (Fared::Limit, None),
            Err(unlinked) => {
                let node = |at: &String| {
                    let end = at.find(']')?;
                    self.by_at.get(&at[..=end]).copied()
                };
                let at = unlinked.at.as_ref().and_then(node);
                (Fared::Fails(unlinked.about, unlinked.message), at)
            }
        }
    }

    /// Links the nodes of `sets`, each set in one module, on `jobs`
    /// threads: how each node fares alone.
    fn each(&self, sets: Vec<Vec<usize>>, jobs: usize) -> Vec<Fared> {
        let fared: Mutex<Vec<Option<Fared>>> =
            Mutex::new(self.nodes.iter().map(|_| None).collect());
        let todo = Mutex::new(sets);
        // The sets being linked, which may leave more to do.
        let busy = AtomicUsize::new(0);
        let work = || loop {
            let set = {
                let mut todo = todo.lock().unwrap();
                match todo.pop() {
                    Some(set) => {
                        busy.fetch_add(1, Ordering::SeqCst);
                        set
                    }
                    None if busy.load(Ordering::SeqCst) == 0 => break,
                    None => {
                        drop(todo);
                        std::thread::sleep(std::time::Duration::from_millis(1));
                        continue;
                    }
                }
            };
            let _busy = Busy(&busy);
            // A panic fails the set, which narrows to the node it's of.
            let (result, about) = crate::caught(|| self.link(self.module(&set)))
                .unwrap_or_else(|panic| (Fared::Fails("the bridge panics".into(), panic), None));
            match (result, set.as_slice()) {
                (Fared::Links, _) => {
                    let mut fared = fared.lock().unwrap();
                    for &n in &set {
                        fared[n] = Some(Fared::Links);
                    }
                }
                (result, [n]) => fared.lock().unwrap()[*n] = Some(result),
                // The node the error is about alone, and the rest; or
                // else each half.
                (_, _) => {
                    let (a, b): (Vec<usize>, Vec<usize>) = match about.filter(|n| set.contains(n)) {
                        Some(n) => (vec![n], set.iter().copied().filter(|m| *m != n).collect()),
                        None => {
                            let (a, b) = set.split_at(set.len() / 2);
                            (a.to_vec(), b.to_vec())
                        }
                    };
                    todo.lock().unwrap().extend([a, b]);
                }
            }
        };
        std::thread::scope(|s| {
            for _ in 0..jobs.max(1) {
                super::spawn(s, work);
            }
        });
        let fared = fared.into_inner().unwrap();
        fared
            .into_iter()
            .map(|f| f.expect("each node fared"))
            .collect()
    }
}

/// Links a module of each node of `ir`'s lowered JSON under `profile`,
/// and one of every node that links. With `alone`, each node has a module
/// to itself.
pub(crate) fn check(ir: &Ir, libs: &[Ir], profile: &Profile, jobs: usize, alone: bool) -> Linked {
    let named_libs = libs_for(ir, libs).unwrap_or_default();
    let lowered = json::lower_with(ir, &named_libs, profile);
    let mut linker = Linker {
        ir,
        libs,
        profile,
        nodes: Vec::new(),
        by_at: HashMap::new(),
        always: Vec::new(),
        carry: false,
        known: Mutex::new(HashMap::new()),
        calls: AtomicUsize::new(0),
    };
    let mut out = Linked::default();
    for key in ["members", "decls", "recs"] {
        for (i, j) in list(&lowered, key).iter().enumerate() {
            let at = format!(".{key}[{i}]");
            let provided = match key {
                "members" => string(j, "role") != Some("import"),
                _ => field(j, "export") == Some(&Json::Bool(true)),
            };
            if provided {
                linker.always.push((j, at));
                continue;
            }
            let mut own = Named::of(profile);
            own.walk(j, &at);
            let mut exports = own.exported();
            exports.sort();
            linker.by_at.insert(at.clone(), linker.nodes.len());
            linker.nodes.push(Node {
                json: j,
                label: label(j),
                exports: exports.join("\n"),
                function: holds(j, |j| string(j, "kind") == Some("fn")),
                at,
            });
        }
    }
    out.nodes = linker.nodes.len() + linker.always.len();

    // A name two nodes type apart shows in no module of one node.
    let mut every = Named::of(profile);
    let mut clashing = Vec::new();
    for (j, at) in &linker.always {
        every.walk(j, at);
    }
    for (n, node) in linker.nodes.iter().enumerate() {
        every.walk(node.json, &node.at);
        if let Some(clash) = every.take_clash() {
            clashing.push(n);
            out.wrong.push(Wrong {
                at: node.label.clone(),
                what: "the lowered JSON types a name two ways".into(),
                detail: clash,
            });
        }
    }

    // The exports first: every other module carries them, unless they
    // don't link.
    linker.carry = !linker.always.is_empty();
    if linker.carry {
        if let (Fared::Fails(what, detail), _) = linker.link(linker.module(&[])) {
            linker.carry = false;
            out.wrong.push(Wrong {
                at: "the exports".into(),
                what,
                detail,
            });
        }
    }

    let mut groups: BTreeMap<(&str, bool), Vec<usize>> = BTreeMap::new();
    for (n, node) in linker.nodes.iter().enumerate() {
        let key = (node.exports.as_str(), node.function);
        groups.entry(key).or_default().push(n);
    }
    let mut sets = Vec::new();
    for ((_, function), group) in groups {
        let size = match (alone, function) {
            (true, _) => 1,
            (false, true) => WITH_FUNCTIONS,
            (false, false) => PLAIN,
        };
        sets.extend(group.chunks(size).map(<[usize]>::to_vec));
    }
    let fared = linker.each(sets, jobs);

    let mut links = Vec::new();
    for (n, (node, fared)) in linker.nodes.iter().zip(fared).enumerate() {
        match fared {
            Fared::Links if clashing.contains(&n) => {}
            Fared::Links => links.push(n),
            Fared::Limit => out.limits += 1,
            Fared::Fails(what, detail) => out.wrong.push(Wrong {
                at: node.label.clone(),
                what,
                detail,
            }),
        }
    }
    if let (Fared::Fails(what, detail), _) = linker.link(linker.module(&links)) {
        out.wrong.push(Wrong {
            at: "the members that link".into(),
            what: format!("together: {what}"),
            detail,
        });
    }
    out.calls = linker.calls.load(Ordering::Relaxed);
    out
}
