//! Lowering makes a declaration up as it reads a type: the stub of a lib
//! type, the enum of the errors a member throws. The IR may then not write
//! what was read: a type parameter's union bound is dropped, an overload
//! is replaced by another, a lib's declaration takes fewer arguments. So
//! once the IR is whole, a made-up declaration stays only where a member
//! names it, or a declaration that stays does.
//!
//! One that stays is part of what names it, the parse's too: the interface
//! of an object type written in place, the dictionary of a utility type,
//! the enum of a union. Nothing can tag it, so it has the features that
//! everything naming it is under (LOWERING.md, "Features").
//!
//! A `buffer` names two declarations without writing their paths:
//! `ArrayBuffer` and `ArrayBufferView`, the classes its derived variants
//! take (IR.md §7).

use std::collections::{BTreeSet, HashMap, HashSet};

use indexmap::IndexSet;
use ts_gen_abi::ir as abi;
use ts_gen_abi::resolve::{libs_for, Context, Location, Symbols, Target};
use ts_gen_abi::union::BUFFER_HANDLES;

/// Drops each of `made_up` that nothing of `ir` names. The source's own
/// declarations stay, named or not. A path resolves as a reader of `ir`
/// has it, against the libs `ir` is with, of those `supplied`.
pub(super) fn sweep(ir: &mut abi::Ir, supplied: &[abi::Ir], made_up: &HashSet<Location>) {
    if made_up.is_empty() {
        return;
    }
    let held = Held {
        made_up,
        named: HashSet::new(),
        by: HashMap::new(),
        open: Vec::new(),
    };
    let Held {
        named: mut held,
        by,
        ..
    } = read(ir, supplied, held);
    let mut todo: Vec<Location> = held.iter().cloned().collect();
    while let Some(at) = todo.pop() {
        for next in by.get(&at).into_iter().flatten() {
            if held.insert(next.clone()) {
                todo.push(next.clone());
            }
        }
    }
    let gone: HashSet<&Location> = made_up.iter().filter(|at| !held.contains(at)).collect();
    if !gone.is_empty() {
        retain(&mut ir.items, None, &mut Vec::new(), &gone);
    }
}

/// Where each type of `ir` is declared. A union alias over its own type
/// parameters is none: it is the enum of each use.
pub(super) fn declared(ir: &abi::Ir) -> HashSet<Location> {
    fn types(
        items: &[abi::Decl],
        module: Option<&str>,
        ns: &mut Vec<String>,
        out: &mut HashSet<Location>,
    ) {
        for d in items {
            let name = match d {
                abi::Decl::Namespace(n) => {
                    ns.push(n.name.clone());
                    types(&n.items, module, ns, out);
                    ns.pop();
                    continue;
                }
                abi::Decl::Module(m) => {
                    types(&m.items, Some(&m.spec), &mut Vec::new(), out);
                    continue;
                }
                abi::Decl::Alias(a) if super::kinds::instantiated(a) => continue,
                abi::Decl::Member(_) => continue,
                abi::Decl::Class(c) => &c.name,
                abi::Decl::Enum(e) => &e.name,
                abi::Decl::Alias(a) => &a.name,
            };
            out.insert(Location {
                module: module.map(str::to_string),
                path: ns.iter().chain([name]).cloned().collect(),
            });
        }
    }
    let mut out = HashSet::new();
    types(&ir.items, None, &mut Vec::new(), &mut out);
    out
}

/// States the features of each of `made_up` that states none: those every
/// site naming it is under, less those of what it is declared in itself.
/// A site is under what it is in states: each namespace or module block,
/// its declaration, its member. One in another of `made_up` is under what
/// that one has, so each has the most that holds of them all, and those
/// that only each other name have none. They are stated in the order `ir`
/// states them first.
pub(super) fn features(ir: &mut abi::Ir, supplied: &[abi::Ir], made_up: &HashSet<Location>) {
    if made_up.is_empty() {
        return;
    }
    let sites = Sites {
        made_up,
        features: IndexSet::new(),
        open: Vec::new(),
        inside: HashMap::new(),
        sites: HashMap::new(),
    };
    let Sites {
        features,
        inside,
        sites,
        ..
    } = read(ir, supplied, sites);
    if features.is_empty() {
        return;
    }
    // Absent, a declaration has every feature, which a site in it adds
    // nothing to: each starts there, and only loses features from then on.
    let mut has: HashMap<&Location, BTreeSet<usize>> = HashMap::new();
    loop {
        let mut changed = false;
        for (at, sites) in sites.iter().filter(|(at, _)| inside.contains_key(at)) {
            let mut all: Option<BTreeSet<usize>> = None;
            for site in sites {
                let mut under = site.stated.clone();
                match site.within.as_ref().map(|within| has.get(within)) {
                    Some(Some(more)) => under.extend(more),
                    Some(None) => continue,
                    None => {}
                }
                all = Some(match all {
                    Some(all) => all.intersection(&under).copied().collect(),
                    None => under,
                });
            }
            if let Some(all) = all.filter(|all| has.get(at) != Some(all)) {
                has.insert(at, all);
                changed = true;
            }
        }
        if !changed {
            break;
        }
    }
    let stated: HashMap<&Location, Vec<String>> = has
        .iter()
        .map(|(at, all)| {
            let own = all.difference(&inside[at]);
            (*at, own.map(|f| features[*f].clone()).collect())
        })
        .filter(|(_, own): &(_, Vec<String>)| !own.is_empty())
        .collect();
    if !stated.is_empty() {
        state(&mut ir.items, None, &mut Vec::new(), &stated);
    }
}

fn state(
    items: &mut [abi::Decl],
    module: Option<&str>,
    ns: &mut Vec<String>,
    stated: &HashMap<&Location, Vec<String>>,
) {
    for d in items {
        let (name, meta) = match d {
            abi::Decl::Namespace(n) => {
                ns.push(n.name.clone());
                state(&mut n.items, module, ns, stated);
                ns.pop();
                continue;
            }
            abi::Decl::Module(m) => {
                state(&mut m.items, Some(&m.spec), &mut Vec::new(), stated);
                continue;
            }
            abi::Decl::Member(_) => continue,
            abi::Decl::Class(c) => (&c.name, &mut c.meta),
            abi::Decl::Enum(e) => (&e.name, &mut e.meta),
            abi::Decl::Alias(a) => (&a.name, &mut a.meta),
        };
        let at = Location {
            module: module.map(str::to_string),
            path: ns.iter().chain([name]).cloned().collect(),
        };
        if let Some(features) = stated.get(&at) {
            meta.attrs.feature = features.clone();
        }
    }
}

fn retain(
    items: &mut Vec<abi::Decl>,
    module: Option<&str>,
    ns: &mut Vec<String>,
    gone: &HashSet<&Location>,
) {
    items.retain_mut(|d| {
        let name = match d {
            abi::Decl::Namespace(n) => {
                let had = n.items.len();
                ns.push(n.name.clone());
                retain(&mut n.items, module, ns, gone);
                ns.pop();
                // A namespace is declared for what it holds.
                return !n.items.is_empty() || had == 0;
            }
            abi::Decl::Module(m) => {
                retain(&mut m.items, Some(&m.spec), &mut Vec::new(), gone);
                return true;
            }
            abi::Decl::Member(_) => return true,
            abi::Decl::Class(c) => &c.name,
            abi::Decl::Enum(e) => &e.name,
            abi::Decl::Alias(a) => &a.name,
        };
        let mut path = ns.clone();
        path.push(name.clone());
        !gone.contains(&Location {
            module: module.map(str::to_string),
            path,
        })
    });
}

/// What a walk of the IR's names is told.
trait Reads {
    /// The walk is in a namespace or a module block, in the declaration
    /// at `at` or in a member, of `meta`, until it leaves it.
    fn enter(&mut self, at: Option<&Location>, meta: &abi::Meta);
    fn leave(&mut self);
    /// A path there names the declaration at `at`.
    fn names(&mut self, at: &Location);
}

/// `reads`, told of every path `ir` names.
fn read<R: Reads>(ir: &abi::Ir, supplied: &[abi::Ir], reads: R) -> R {
    let libs = libs_for(ir, supplied).unwrap_or_default();
    let mut names = Names {
        symbols: &Symbols::with_libs(ir, &libs),
        reads,
    };
    names.items(&ir.items, &Context::default());
    names.reads
}

/// What the IR names: by a member or a declaration of the source's, and by
/// each made-up declaration.
struct Held<'a> {
    made_up: &'a HashSet<Location>,
    /// What is named where the walk is: by the made-up declaration being
    /// read, or else by what stays.
    named: HashSet<Location>,
    by: HashMap<Location, HashSet<Location>>,
    /// What the walk is in: a made-up declaration, with what was named
    /// around it.
    open: Vec<Option<(Location, HashSet<Location>)>>,
}

impl Reads for Held<'_> {
    fn enter(&mut self, at: Option<&Location>, _: &abi::Meta) {
        let made_up = at.filter(|at| self.made_up.contains(at));
        let outer = made_up.map(|at| (at.clone(), std::mem::take(&mut self.named)));
        self.open.push(outer);
    }

    fn leave(&mut self) {
        if let Some(Some((at, outer))) = self.open.pop() {
            let own = std::mem::replace(&mut self.named, outer);
            self.by.insert(at, own);
        }
    }

    fn names(&mut self, at: &Location) {
        self.named.insert(at.clone());
    }
}

/// A place that names a made-up declaration: the features stated by what
/// it is in, and the made-up declaration with none of its own it is in.
#[derive(PartialEq, Eq, Hash)]
struct Site {
    stated: BTreeSet<usize>,
    within: Option<Location>,
}

/// The sites naming each made-up declaration. A feature is its place in
/// `features`.
struct Sites<'a> {
    made_up: &'a HashSet<Location>,
    /// Every feature stated, in the order of the walk.
    features: IndexSet<String>,
    /// What the walk is in, outermost first: the features each states, and
    /// the made-up declaration one that states none is.
    open: Vec<(Vec<usize>, Option<Location>)>,
    /// The features of what each made-up declaration that states none is
    /// declared in.
    inside: HashMap<Location, BTreeSet<usize>>,
    sites: HashMap<Location, HashSet<Site>>,
}

impl Sites<'_> {
    fn stated(&self) -> BTreeSet<usize> {
        self.open.iter().flat_map(|(fs, _)| fs).copied().collect()
    }
}

impl Reads for Sites<'_> {
    fn enter(&mut self, at: Option<&Location>, meta: &abi::Meta) {
        let stated = &meta.attrs.feature;
        let stated: Vec<usize> = (stated.iter())
            .map(|f| self.features.insert_full(f.clone()).0)
            .collect();
        let made_up = at.filter(|at| stated.is_empty() && self.made_up.contains(at));
        if let Some(at) = made_up {
            self.inside.insert(at.clone(), self.stated());
        }
        self.open.push((stated, made_up.cloned()));
    }

    fn leave(&mut self) {
        self.open.pop();
    }

    fn names(&mut self, at: &Location) {
        if self.made_up.contains(at) {
            let site = Site {
                stated: self.stated(),
                within: self.open.iter().rev().find_map(|(_, at)| at.clone()),
            };
            self.sites.entry(at.clone()).or_default().insert(site);
        }
    }
}

struct Names<'a, R> {
    symbols: &'a Symbols<'a>,
    reads: R,
}

impl<R: Reads> Names<'_, R> {
    fn path(&mut self, path: &abi::Path, cx: &Context<'_>) {
        if let Some(Target::Decl(at, _)) = self.symbols.resolve(path, cx) {
            self.reads.names(at);
        }
    }

    fn ty(&mut self, t: &abi::Type, cx: &Context<'_>) {
        t.walk(&mut |t| match t {
            abi::Type::Named(r) => self.path(&r.path, cx),
            abi::Type::Future(_, e) => self.path(e, cx),
            abi::Type::Fn(f) => f.throws.iter().for_each(|e| self.path(e, cx)),
            abi::Type::Buffer => {
                for class in BUFFER_HANDLES {
                    self.path(&abi::Path::rooted([class]), cx);
                }
            }
            _ => {}
        });
    }

    fn tparams(&mut self, ps: &[abi::TypeParam], cx: &Context<'_>) {
        for p in ps {
            match &p.bound {
                Some(abi::Bound::Subtype(t) | abi::Bound::KeyOf(t)) => self.ty(t, cx),
                Some(abi::Bound::In(ts)) => ts.iter().for_each(|t| self.ty(t, cx)),
                None => {}
            }
            p.default.iter().for_each(|t| self.ty(t, cx));
        }
    }

    /// A template's path runs through IR members from a class, which any
    /// of its prefixes may name.
    fn expr(&mut self, e: &abi::Expr, cx: &Context<'_>) {
        match e {
            abi::Expr::Lit(_) | abi::Expr::Undefined | abi::Expr::Spread(_) => {}
            abi::Expr::Ref { path, call } => {
                for n in 1..=path.len() {
                    self.path(&abi::Path::new(path[..n].iter().cloned()), cx);
                }
                call.iter().flatten().for_each(|e| self.expr(e, cx));
            }
            abi::Expr::Array(es) => es.iter().for_each(|e| self.expr(e, cx)),
            abi::Expr::Fill { fields, .. } => fields.iter().for_each(|(_, e)| self.expr(e, cx)),
        }
    }

    fn meta(&mut self, meta: &abi::Meta, cx: &Context<'_>) {
        for entry in &meta.attrs.js {
            match entry {
                abi::JsEntry::Instance(preds) => preds
                    .iter()
                    .filter_map(|p| p.of.as_ref())
                    .for_each(|p| self.path(p, cx)),
                abi::JsEntry::Args(ts) | abi::JsEntry::Super(ts) => {
                    ts.iter().for_each(|e| self.expr(e, cx))
                }
                abi::JsEntry::Object(e) | abi::JsEntry::Let(_, e) | abi::JsEntry::Cancel(e) => {
                    self.expr(e, cx)
                }
                _ => {}
            }
        }
    }

    fn member(&mut self, m: &abi::Member, cx: &Context<'_>) {
        let cx = cx.with_tparams(&m.tparams);
        self.reads.enter(None, &m.meta);
        self.tparams(&m.tparams, &cx);
        self.meta(&m.meta, &cx);
        m.params.iter().for_each(|p| self.ty(&p.ty, &cx));
        self.ty(&m.result, &cx);
        m.throws.iter().for_each(|e| self.path(e, &cx));
        self.reads.leave();
    }

    fn items(&mut self, items: &[abi::Decl], cx: &Context<'_>) {
        for d in items {
            let (name, meta) = match d {
                abi::Decl::Namespace(n) => {
                    let mut cx = cx.clone();
                    cx.namespace.push(&n.name);
                    self.reads.enter(None, &n.meta);
                    self.items(&n.items, &cx);
                    self.reads.leave();
                    continue;
                }
                abi::Decl::Module(m) => {
                    let cx = Context {
                        module: Some(&m.spec),
                        ..Context::default()
                    };
                    self.reads.enter(None, &m.meta);
                    self.items(&m.items, &cx);
                    self.reads.leave();
                    continue;
                }
                abi::Decl::Member(m) => {
                    self.member(m, cx);
                    continue;
                }
                abi::Decl::Class(c) => (&c.name, &c.meta),
                abi::Decl::Enum(e) => (&e.name, &e.meta),
                abi::Decl::Alias(a) => (&a.name, &a.meta),
            };
            let mut path: Vec<String> = cx.namespace.iter().map(|n| n.to_string()).collect();
            path.push(name.clone());
            let at = Location {
                module: cx.module.map(str::to_string),
                path,
            };
            self.reads.enter(Some(&at), meta);
            match d {
                abi::Decl::Class(c) => {
                    let cx = cx.with_class(c);
                    self.meta(&c.meta, &cx);
                    self.tparams(&c.tparams, &cx);
                    for parent in c.extends.iter().chain(&c.implements) {
                        self.path(&parent.path, &cx);
                        parent.args.iter().for_each(|t| self.ty(t, &cx));
                    }
                    for (key, row) in c.assoc.iter().flat_map(|a| &a.rows) {
                        self.ty(key, &cx);
                        self.ty(row, &cx);
                    }
                    c.members.iter().for_each(|m| self.member(m, &cx));
                }
                abi::Decl::Enum(e) => {
                    e.extends.iter().for_each(|p| self.path(p, cx));
                    for arm in &e.arms {
                        self.meta(&arm.meta, cx);
                        arm.payload.iter().for_each(|t| self.ty(t, cx));
                    }
                    e.members.iter().for_each(|m| self.member(m, cx));
                }
                abi::Decl::Alias(a) => {
                    let cx = cx.with_tparams(&a.tparams);
                    self.tparams(&a.tparams, &cx);
                    self.ty(&a.ty, &cx);
                }
                _ => {}
            }
            self.reads.leave();
        }
    }
}
