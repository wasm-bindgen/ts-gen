//! Declares every union as an enum, so the IR is left with no `|`: a
//! generator binds one type per declaration, and reads no union by its
//! arms.
//!
//! A union an alias of the source names is the enum of that name. Any
//! other is one enum with every use of the same arms it's linked to: one
//! in the same class, interface or function, or one of the same name, a
//! property's, a parameter's, or a callable's for its result. Linking
//! carries, so the uses of one enum are those of one part of the API,
//! however the declarations are ordered.
//!
//! The enum is named for its uses where they agree on a name. Where it
//! has one owner the name is the path to the value, `<Owner><Use>`, and
//! `<Owner><Method>Result` for what a method gives, so a declaration of
//! another owner renames it only by using the same arms under the same
//! name; beside a declaration of that name it is `<Owner><Use>Kind`.
//! Where several owners share it, it is `<Use>Kind`. Where its uses have
//! several names, or another enum is named so too, it is named for its
//! arms, and is then the one enum of those arms in the container. A union
//! inside another's arm is no use's own and gives it no name.
//!
//! An enum has no type parameters. A union alias that has them is the
//! enum of each use's arguments, named as the alias for its defaults and
//! as any union the use writes for others, and an arm naming a type
//! parameter still open there is `Any`.
//!
//! Literals alone as a type argument are an element of a parameter's bound
//! (IR.md §13), so one set of them is one enum everywhere, named for its
//! literals.

use std::collections::{HashMap, HashSet};

use indexmap::IndexMap;
use ts_gen_abi::ir as abi;
use ts_gen_abi::resolve::{libs_for, Context, Symbols, Target, TypeDecl};
use ts_gen_abi::text::print_type;

use super::names;

/// Where a union is written: the class, interface or function, and the
/// property, parameter or callable.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct Site {
    owner: Option<String>,
    anchor: String,
    /// A union alias's own: its name is the alias's.
    alias: bool,
    role: Role,
    /// Inside another union of the use, which is the one the use names.
    nested: bool,
}

/// What a use is to its owner.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Role {
    /// A value it holds or takes: a property, a parameter.
    Value,
    /// What its method gives.
    Result,
    /// What it gives itself, being a function.
    Own,
}

impl Site {
    fn new(owner: Option<&str>, anchor: &str) -> Site {
        Site {
            owner: owner.map(names::pascal),
            anchor: names::pascal(anchor),
            alias: false,
            role: Role::Value,
            nested: false,
        }
    }

    /// The result of the callable `name`, a function where it has no
    /// owner.
    fn result(owner: Option<&str>, name: &str) -> Site {
        Site {
            role: match owner {
                Some(_) => Role::Result,
                None => Role::Own,
            },
            ..Site::new(owner.or(Some(name)), name)
        }
    }

    fn alias(name: &str) -> Site {
        Site {
            owner: None,
            anchor: name.to_string(),
            alias: true,
            role: Role::Value,
            nested: false,
        }
    }

    fn within(&self) -> Site {
        Site {
            nested: true,
            ..self.clone()
        }
    }

    /// The name its owner gives its union: the path to the value, a
    /// method's name being what it does and not what it gives.
    fn owned(&self) -> Option<String> {
        let owner = self.owner.as_deref().filter(|_| !self.nested)?;
        Some(match self.role {
            Role::Value => format!("{owner}{}", self.anchor),
            Role::Result => suffixed(&format!("{owner}{}", self.anchor), "Result"),
            Role::Own => suffixed(owner, "Result"),
        })
    }

    /// The name the use gives its union.
    fn label(&self) -> Option<String> {
        match (self.nested, self.alias) {
            (true, _) => None,
            (false, true) => Some(self.anchor.clone()),
            (false, false) => Some(kind(&self.anchor)),
        }
    }
}

/// `Content` → `ContentKind`. A use already named a kind isn't one twice.
fn kind(words: &str) -> String {
    suffixed(words, "Kind")
}

fn suffixed(words: &str, suffix: &str) -> String {
    match words.ends_with(suffix) {
        true => words.to_string(),
        false => format!("{words}{suffix}"),
    }
}

/// Declares an enum for every union of `ir`, after the declarations of
/// the container it's written in. What it couldn't declare is returned,
/// for a warning.
pub(super) fn name_unions(ir: &mut abi::Ir, libs: &[abi::Ir]) -> Vec<String> {
    let snapshot = ir.clone();
    let with = libs_for(&snapshot, libs).unwrap_or_default();
    let symbols = Symbols::with_libs(&snapshot, &with);
    let mut taken = HashSet::new();
    declared(&snapshot.items, &mut taken);
    for lib in libs {
        declared(&lib.items, &mut taken);
    }
    let mut pass = Pass {
        symbols: &symbols,
        taken,
        lib: ir.lib.is_some(),
        rewriting: false,
        uses: IndexMap::new(),
        named: HashMap::new(),
        aliases: HashMap::new(),
        aliased: Vec::new(),
        scoped: HashMap::new(),
        enums: IndexMap::new(),
        elements: HashMap::new(),
        root: Vec::new(),
        warnings: Vec::new(),
    };
    pass.seed(&snapshot.items, &Context::default());
    pass.container(&snapshot.items, &mut ir.items, &Context::default());
    ir.items.extend(pass.root.drain(..).map(abi::Decl::Enum));
    let Pass {
        mut warnings,
        mut taken,
        aliased,
        ..
    } = pass;
    declared(&ir.items, &mut taken);
    warnings.extend(super::tops::state(ir, libs, &aliased, taken));
    warnings
}

/// Every name a path could mean: declarations at any depth, type
/// parameters and associated types. A union alias with type parameters
/// isn't declared, so its name is free for the enum of a use.
fn declared(items: &[abi::Decl], out: &mut HashSet<String>) {
    let tparams = |ps: &[abi::TypeParam], out: &mut HashSet<String>| {
        out.extend(ps.iter().map(|p| p.name.clone()));
    };
    for d in items {
        match d {
            abi::Decl::Namespace(n) => {
                out.insert(n.name.clone());
                declared(&n.items, out);
            }
            abi::Decl::Module(m) => declared(&m.items, out),
            abi::Decl::Class(c) => {
                out.insert(c.name.clone());
                tparams(&c.tparams, out);
                out.extend(c.assoc.iter().map(|a| a.name.clone()));
                c.members.iter().for_each(|m| tparams(&m.tparams, out));
            }
            abi::Decl::Enum(e) => {
                out.insert(e.name.clone());
            }
            abi::Decl::Alias(a) => {
                if !(instantiated(a)) {
                    out.insert(a.name.clone());
                }
                tparams(&a.tparams, out);
            }
            abi::Decl::Member(m) => tparams(&m.tparams, out),
        }
    }
}

/// Whether `a` is a union over its own type parameters: no declaration,
/// and the enum of each use's arguments.
fn instantiated(a: &abi::Alias) -> bool {
    !a.tparams.is_empty() && matches!(bare(&a.ty), abi::Type::Union(_))
}

fn bare(mut t: &abi::Type) -> &abi::Type {
    while let abi::Type::Nullable(inner, _) = t {
        t = inner;
    }
    t
}

fn optional(mut t: abi::Type, undefined: bool, null: bool) -> abi::Type {
    if undefined {
        t = abi::Type::optional(t, false);
    }
    if null {
        t = abi::Type::optional(t, true);
    }
    t
}

/// The name of a union by its arms (`StrOrBlob`), each named once. One
/// over [`NAME_LIMIT`] characters keeps its leading arms, the first two
/// whatever their length, and counts the rest.
fn spelled(arms: &[abi::Type]) -> String {
    use ts_gen_abi::naming::{arm_name, enum_name};
    let strings = arms
        .iter()
        .any(|a| matches!(a, abi::Type::Lit(abi::Literal::Str(_))));
    let numbers = arms.iter().any(|a| {
        matches!(
            a,
            abi::Type::Lit(abi::Literal::Int(_) | abi::Literal::Float(_))
        )
    });
    let mut names: Vec<(String, bool)> = Vec::new();
    for a in arms {
        let other = strings && matches!(a, abi::Type::Str | abi::Type::StrBox)
            || numbers && *a == abi::Type::ScalarBox(abi::Scalar::F64);
        let name = (arm_name(a), other);
        if !names.contains(&name) {
            names.push(name);
        }
    }
    let full = enum_name(names.iter().map(|(n, other)| (n.as_str(), *other)));
    let len = |s: &str| s.chars().count();
    let named: Vec<&str> = names
        .iter()
        .filter(|a| !a.1)
        .map(|a| a.0.as_str())
        .collect();
    if len(&full) <= NAME_LIMIT || named.len() < 3 {
        return full;
    }
    let mut keep = 2;
    let mut kept = len(named[0]) + 2 + len(named[1]);
    for arm in &named[2..] {
        kept += 2 + len(arm);
        if kept > NAME_KEPT {
            break;
        }
        keep += 1;
    }
    let short = format!("{}Or{}More", named[..keep].join("Or"), named.len() - keep);
    match len(&short) < len(&full) {
        true => short,
        false => full,
    }
}

const NAME_LIMIT: usize = 64;
const NAME_KEPT: usize = 48;

fn literals(arms: &[abi::Type]) -> bool {
    arms.iter().all(|a| matches!(a, abi::Type::Lit(_)))
}

use super::tops::{scope, Scope};

struct Pass<'a> {
    symbols: &'a Symbols<'a>,
    taken: HashSet<String>,
    /// The IR is a lib's.
    lib: bool,
    /// The second walk of a container, which writes what the first named.
    rewriting: bool,
    /// Each union each site of the container writes, with the name its
    /// arms spell.
    /// The name of each use's arms, and whether they are one literal.
    uses: IndexMap<(Site, String), (String, bool)>,
    named: HashMap<(Site, String), String>,
    /// The aliases of the container that are each the enum of its own
    /// union, by the union's arms.
    aliases: HashMap<String, Vec<String>>,
    /// Every enum a union alias declared, with its container.
    aliased: Vec<(Scope, String)>,
    /// The container's enums, by name.
    enums: IndexMap<String, abi::Enum>,
    /// The enum of each set of literals a type argument is, by the set.
    elements: HashMap<String, String>,
    /// The alias of each set of literals in a namespace or a module, by
    /// its container and the set.
    scoped: HashMap<(Scope, String), String>,
    /// The enums of [`Pass::elements`], declared at the top level.
    root: Vec<abi::Enum>,
    warnings: Vec<String>,
}

impl<'a> Pass<'a> {
    /// A top-level alias of literals alone is the enum of its set.
    fn seed(&mut self, items: &'a [abi::Decl], cx: &Context<'a>) {
        for d in items {
            match d {
                abi::Decl::Namespace(n) => {
                    let mut inner = cx.clone();
                    inner.namespace.push(&n.name);
                    self.seed(&n.items, &inner);
                }
                abi::Decl::Module(m) => {
                    let inner = Context {
                        module: Some(&m.spec),
                        ..Context::default()
                    };
                    self.seed(&m.items, &inner);
                }
                abi::Decl::Alias(a) if a.tparams.is_empty() => {
                    let (abi::Type::Union(arms), false, false) = self.symbols.empties(&a.ty, cx)
                    else {
                        continue;
                    };
                    if !literals(&arms) {
                        continue;
                    }
                    let key = print_type(&abi::Type::Union(arms));
                    match scope(cx) {
                        (None, ns) if ns.is_empty() => {
                            self.elements.entry(key).or_insert(a.name.clone());
                        }
                        at => {
                            self.scoped.entry((at, key)).or_insert(a.name.clone());
                        }
                    }
                }
                _ => {}
            }
        }
    }

    /// The alias of the literals `key` in the container of `cx` or one
    /// around it, as a path from `cx`.
    fn scoped_alias(&self, key: &str, cx: &Context<'a>) -> Option<abi::Path> {
        let (module, mut ns) = scope(cx);
        let own = ns.len();
        loop {
            let at = (module.clone(), ns.clone());
            if let Some(name) = self.scoped.get(&(at, key.to_string())) {
                let mut segments = ns.clone();
                segments.push(name.clone());
                return Some(match (ns.len() == own, &module) {
                    (true, _) => abi::Path::new([name.clone()]),
                    (false, Some(m)) => abi::Path {
                        base: abi::Base::Module(m.clone()),
                        segments,
                    },
                    (false, None) => abi::Path {
                        base: abi::Base::Root,
                        segments,
                    },
                });
            }
            ns.pop()?;
        }
    }

    fn container(&mut self, from: &'a [abi::Decl], to: &mut Vec<abi::Decl>, cx: &Context<'a>) {
        for (d, out) in from.iter().zip(to.iter_mut()) {
            match (d, out) {
                (abi::Decl::Namespace(n), abi::Decl::Namespace(out)) => {
                    let mut inner = cx.clone();
                    inner.namespace.push(&n.name);
                    self.container(&n.items, &mut out.items, &inner);
                }
                (abi::Decl::Module(m), abi::Decl::Module(out)) => {
                    let inner = Context {
                        module: Some(&m.spec),
                        ..Context::default()
                    };
                    self.container(&m.items, &mut out.items, &inner);
                    // An alias that is the enum of each use is exported as the
                    // enum of that name, where a use in the module declares it.
                    let gone = |name: &str| {
                        m.items.iter().any(
                            |d| matches!(d, abi::Decl::Alias(a) if a.name == name && instantiated(a)),
                        )
                    };
                    let declared = |name: &str| {
                        let named =
                            |d: &abi::Decl| matches!(d, abi::Decl::Enum(e) if e.name == name);
                        out.items.iter().any(named)
                    };
                    let kept: Option<Vec<_>> = out.exports.as_ref().map(|exports| {
                        let stays = |e: &&abi::ExportName| !gone(&e.name) || declared(&e.name);
                        exports.iter().filter(stays).cloned().collect()
                    });
                    out.exports = kept;
                }
                _ => {}
            }
        }
        self.rewriting = false;
        self.uses.clear();
        self.aliases.clear();
        for d in from {
            self.decl(d, cx);
        }
        self.named = self.assign();
        self.rewriting = true;
        self.enums.clear();
        let mut kept = Vec::with_capacity(to.len());
        for (d, out) in from.iter().zip(std::mem::take(to)) {
            match d {
                abi::Decl::Namespace(_) | abi::Decl::Module(_) => kept.push(out),
                _ => kept.extend(self.decl(d, cx)),
            }
        }
        kept.extend(
            std::mem::take(&mut self.enums)
                .into_values()
                .map(abi::Decl::Enum),
        );
        *to = kept;
    }

    /// A name for each union of each site.
    ///
    /// Uses of the same arms are one enum where they share an owner or a
    /// name, and so on through each other. It takes the name its uses
    /// agree on, its one owner's for it or else the use's alone, where it
    /// alone takes it, and otherwise the name of its arms, which every
    /// enum of those arms so named shares.
    fn assign(&mut self) -> HashMap<(Site, String), String> {
        let uses: Vec<(&Site, &String, &(String, bool))> =
            self.uses.iter().map(|((s, k), c)| (s, k, c)).collect();
        let mut group: Vec<usize> = (0..uses.len()).collect();
        fn root(group: &mut [usize], mut i: usize) -> usize {
            while group[i] != i {
                group[i] = group[group[i]];
                i = group[i];
            }
            i
        }
        let mut by_owner: HashMap<(&str, &str), usize> = HashMap::new();
        let mut by_label: HashMap<(&str, String), usize> = HashMap::new();
        for (i, (site, key, _)) in uses.iter().enumerate() {
            let mut link = |other: usize| {
                let (a, b) = (root(&mut group, i), root(&mut group, other));
                group[a.max(b)] = a.min(b);
            };
            if let Some(owner) = &site.owner {
                link(*by_owner.entry((key, owner)).or_insert(i));
            }
            if let Some(label) = site.label() {
                link(*by_label.entry((key, label)).or_insert(i));
            }
        }
        struct Group<'s> {
            key: &'s str,
            contents: &'s str,
            lone: bool,
            anchors: Vec<&'s str>,
            labels: Vec<String>,
            owners: Vec<Option<&'s str>>,
            owned: Vec<String>,
        }
        let mut groups: IndexMap<usize, Group<'_>> = IndexMap::new();
        for (i, (site, key, contents)) in uses.iter().enumerate() {
            let g = groups.entry(root(&mut group, i)).or_insert(Group {
                key,
                contents: &contents.0,
                lone: contents.1,
                anchors: Vec::new(),
                labels: Vec::new(),
                owners: Vec::new(),
                owned: Vec::new(),
            });
            let owner = site.owner.as_deref();
            if let Some(label) = site.label().filter(|l| !g.labels.contains(l)) {
                g.labels.push(label);
            }
            if !g.owners.contains(&owner) {
                g.owners.push(owner);
            }
            if let Some(owned) = site.owned().filter(|o| !g.owned.contains(o)) {
                g.owned.push(owned);
            }
            let value = site.role == Role::Value && !site.nested && !site.alias;
            if value && !g.anchors.contains(&site.anchor.as_str()) {
                g.anchors.push(&site.anchor);
            }
        }
        let mut names: Vec<Option<String>> = vec![None; groups.len()];
        let mut given: HashSet<String> = HashSet::new();
        // `Kind` or `Result` alone is the name of no use.
        let free = |name: &str, given: &HashSet<String>| {
            !matches!(name, "Kind" | "Result")
                && !self.taken.contains(name)
                && !given.contains(name)
        };
        // The one alias of its arms is every use's name for them.
        let mut aliased: HashMap<&str, Vec<&str>> = HashMap::new();
        for (key, names) in &self.aliases {
            aliased
                .entry(key)
                .or_default()
                .extend(names.iter().map(String::as_str));
        }
        for (site, key, _) in uses.iter().filter(|(s, ..)| s.alias && !s.nested) {
            let names = aliased.entry(key).or_default();
            if !names.contains(&site.anchor.as_str()) {
                names.push(&site.anchor);
            }
        }
        for (i, g) in groups.values().enumerate() {
            if let Some([one]) = aliased.get(g.key).map(Vec::as_slice) {
                names[i] = Some(one.to_string());
                given.insert(one.to_string());
            }
        }
        let agreed = |g: &Group<'_>| match &g.labels[..] {
            [one] => Some(one.clone()),
            _ => None,
        };
        // One owner's name for it, so no other owner's declarations name
        // its enum.
        let owned = |g: &Group<'_>| match (&g.owners[..], &g.owned[..]) {
            ([Some(_)], [one]) => Some(one.clone()),
            _ => None,
        };
        // Beside a declaration of that name it is the kind of it. A
        // literal alone is named for itself instead.
        let kinded = |g: &Group<'_>| owned(g).filter(|_| !g.lone).map(|name| kind(&name));
        // Several owners share the name of the use alone: a part of their
        // names would be a guess at what they share.
        let shared = |g: &Group<'_>| match &g.owners[..] {
            [Some(_)] => None,
            _ => agreed(g),
        };
        for tier in [
            &owned as &dyn Fn(&Group<'_>) -> Option<String>,
            &kinded,
            &shared,
        ] {
            // A literal alone yields the name to an enum of more: the use's
            // other values name the use.
            let mut claims: HashMap<String, (usize, usize)> = HashMap::new();
            for (g, name) in groups.values().zip(&names) {
                if let (None, Some(wanted)) = (name, tier(g)) {
                    let c = claims.entry(wanted).or_default();
                    *(if g.lone { &mut c.1 } else { &mut c.0 }) += 1;
                }
            }
            let mut taking = Vec::new();
            for (i, g) in groups.values().enumerate() {
                if let (None, Some(wanted)) = (&names[i], tier(g)) {
                    let only =
                        matches!((g.lone, claims[&wanted]), (false, (1, _)) | (true, (0, 1)));
                    if only && free(&wanted, &given) {
                        taking.push((i, wanted));
                    }
                }
            }
            for (i, name) in taking {
                given.insert(name.clone());
                names[i] = Some(name);
            }
        }
        // The enum of each arms named for them. A literal alone is named
        // for the value it is of too, since the literal alone is a word of
        // any meaning (`ModeByob`).
        let mut spelled: HashMap<&str, String> = HashMap::new();
        for (i, g) in groups.values().enumerate() {
            if names[i].is_some() {
                continue;
            }
            if !spelled.contains_key(g.key) {
                let contents = match (&g.anchors[..], g.lone) {
                    ([one], true) => format!("{one}{}", g.contents),
                    _ => g.contents.to_string(),
                };
                let mut n = 1;
                let name = loop {
                    let name = match n {
                        1 => contents.clone(),
                        _ => format!("{contents}{n}"),
                    };
                    if free(&name, &given) {
                        break name;
                    }
                    n += 1;
                };
                given.insert(name.clone());
                spelled.insert(g.key, name);
            }
            names[i] = Some(spelled[g.key].clone());
        }
        let at: HashMap<usize, usize> = groups.keys().enumerate().map(|(i, r)| (*r, i)).collect();
        let mut out = HashMap::new();
        for (i, (site, key, _)) in uses.iter().enumerate() {
            let name = names[at[&root(&mut group, i)]].clone().unwrap();
            out.insert(((*site).clone(), (*key).clone()), name);
        }
        out
    }

    /// `d` with its unions declared; `None` for an alias that is the enum
    /// of each use.
    fn decl(&mut self, d: &'a abi::Decl, cx: &Context<'a>) -> Option<abi::Decl> {
        Some(match d {
            abi::Decl::Namespace(_) | abi::Decl::Module(_) => d.clone(),
            abi::Decl::Class(c) => {
                let inner = cx.with_class(c);
                let site = Site::new(None, &c.name);
                let mut out = c.clone();
                out.tparams = self.tparams(&c.tparams, &site, &inner);
                for r in &mut out.extends {
                    r.args = r.args.iter().map(|t| self.arg(t, &inner, &site)).collect();
                }
                for a in &mut out.assoc {
                    let site = Site::new(Some(&c.name), &a.name);
                    for (element, t) in &mut a.rows {
                        *element = self.element(element, &inner, &site);
                        *t = self.fix(t, &inner, &site);
                    }
                }
                out.members = c
                    .members
                    .iter()
                    .map(|m| self.member(m, Some(&c.name), &inner))
                    .collect();
                abi::Decl::Class(out)
            }
            abi::Decl::Enum(e) => {
                let site = Site::new(None, &e.name);
                let mut out = e.clone();
                for t in out.arms.iter_mut().flat_map(|a| &mut a.payload) {
                    *t = self.fix(t, cx, &site);
                }
                out.members = e
                    .members
                    .iter()
                    .map(|m| self.member(m, Some(&e.name), cx))
                    .collect();
                abi::Decl::Enum(out)
            }
            abi::Decl::Member(m) => abi::Decl::Member(self.member(m, None, cx)),
            abi::Decl::Alias(a) if instantiated(a) => {
                // A lib states it at its defaults, read there or not: an
                // input against the lib names the enum.
                if self.lib {
                    let bare = abi::Type::named([a.name.as_str()]);
                    self.fix(&bare, cx, &Site::alias(&a.name));
                }
                return None;
            }
            abi::Decl::Alias(a) => {
                let inner = cx.with_tparams(&a.tparams);
                let site = Site::new(None, &a.name);
                let mut out = a.clone();
                out.tparams = self.tparams(&a.tparams, &site, &inner);
                match self.symbols.empties(&a.ty, &inner) {
                    // The alias is the name of its own union.
                    (abi::Type::Union(arms), false, false) => {
                        if !self.rewriting {
                            let key = self.key(&arms, &inner);
                            self.aliases.entry(key).or_default().push(a.name.clone());
                        }
                        let arms = self.arms(&arms, &inner, &site);
                        match self.declare(&a.name, &arms) {
                            Some(mut e) => {
                                e.meta = a.meta.clone();
                                if self.rewriting {
                                    self.aliased.push((scope(cx), a.name.clone()));
                                }
                                return Some(abi::Decl::Enum(e));
                            }
                            None => out.ty = abi::Type::Any,
                        }
                    }
                    _ => out.ty = self.fix(&a.ty, &inner, &site),
                }
                abi::Decl::Alias(out)
            }
        })
    }

    fn member(&mut self, m: &'a abi::Member, owner: Option<&str>, cx: &Context<'a>) -> abi::Member {
        let inner = cx.with_tparams(&m.tparams);
        let name = match &m.kind {
            abi::MemberKind::New(n) => n.as_deref().unwrap_or("new"),
            abi::MemberKind::Method(n) | abi::MemberKind::Get(n) | abi::MemberKind::Set(n) => n,
        };
        let property = matches!(m.kind, abi::MemberKind::Get(_) | abi::MemberKind::Set(_));
        let own = Site::new(owner, name);
        let mut out = m.clone();
        out.tparams = self.tparams(&m.tparams, &own, &inner);
        for p in &mut out.params {
            let site = match property {
                true => own.clone(),
                // A function is the owner of its parameters.
                false => Site::new(owner.or(Some(name)), &p.name),
            };
            p.ty = self.fix(&p.ty, &inner, &site);
        }
        let result = match property {
            true => own,
            false => Site::result(owner, name),
        };
        out.result = self.fix(&m.result, &inner, &result);
        out
    }

    fn tparams(
        &mut self,
        ps: &[abi::TypeParam],
        site: &Site,
        cx: &Context<'a>,
    ) -> Vec<abi::TypeParam> {
        let mut out = ps.to_vec();
        for p in &mut out {
            let of_elements = matches!(p.bound, Some(abi::Bound::In(_)));
            match &mut p.bound {
                Some(abi::Bound::Subtype(t) | abi::Bound::KeyOf(t)) => *t = self.fix(t, cx, site),
                Some(abi::Bound::In(ts)) => {
                    for t in ts {
                        *t = self.element(t, cx, site);
                    }
                }
                None => {}
            }
            if let Some(t) = &mut p.default {
                *t = match of_elements {
                    true => self.element(t, cx, site),
                    false => self.arg(t, cx, site),
                };
            }
        }
        out
    }

    /// A type argument: literals alone are an element.
    fn arg(&mut self, t: &abi::Type, cx: &Context<'a>, site: &Site) -> abi::Type {
        match t {
            abi::Type::Union(_) => self.element(t, cx, site),
            _ => self.fix(t, cx, site),
        }
    }

    /// An element of a bound (IR.md §13), or the argument that is one:
    /// literals alone are the one enum of their set.
    fn element(&mut self, t: &abi::Type, cx: &Context<'a>, site: &Site) -> abi::Type {
        let abi::Type::Union(_) = t else {
            return self.fix(t, cx, site);
        };
        let (abi::Type::Union(arms), false, false) = self.symbols.empties(t, cx) else {
            return self.fix(t, cx, site);
        };
        if !literals(&arms) {
            return self.fix(t, cx, site);
        }
        let key = print_type(&abi::Type::Union(arms.clone()));
        if let Some(path) = self.scoped_alias(&key, cx) {
            return abi::Type::Named(abi::TypeRef {
                path,
                args: Vec::new(),
            });
        }
        if !self.elements.contains_key(&key) {
            let Ok(mut e) = ts_gen_abi::union::decl(&arms) else {
                self.warnings
                    .push(format!("`{key}` makes no enum, so it reads as `Any`"));
                return abi::Type::Any;
            };
            let (base, mut n) = (e.name.clone(), 1);
            while self.taken.contains(&e.name) {
                n += 1;
                e.name = format!("{base}{n}");
            }
            self.taken.insert(e.name.clone());
            self.elements.insert(key.clone(), e.name.clone());
            self.root.push(e);
        }
        let name = self.elements[&key].clone();
        let mut path = abi::Path::new([name]);
        if cx.module.is_some() || !cx.namespace.is_empty() {
            path.base = abi::Base::Root;
        }
        abi::Type::Named(abi::TypeRef {
            path,
            args: Vec::new(),
        })
    }

    /// The arms the union `t` reads as, with a named set of string
    /// literals it writes beside another type as the arm naming the set:
    /// its literals are that enum's, and listed in place only among
    /// literals alone.
    fn refold(&self, t: &abi::Type, mut arms: Vec<abi::Type>, cx: &Context<'a>) -> Vec<abi::Type> {
        let abi::Type::Union(written) = bare(t) else {
            return arms;
        };
        if literals(&arms) {
            return arms;
        }
        for w in written {
            let (abi::Type::Named(r), (set, false, false)) =
                (w, self.symbols.union(std::slice::from_ref(w), cx))
            else {
                continue;
            };
            let strings = |a: &abi::Type| matches!(a, abi::Type::Lit(abi::Literal::Str(_)));
            if !r.args.is_empty() || !set.iter().all(strings) {
                continue;
            }
            let Some(at) = arms.iter().position(|a| set.contains(a)) else {
                continue;
            };
            arms.retain(|a| !set.contains(a));
            arms.insert(at, w.clone());
        }
        arms
    }

    /// `t` with the enum of each union in it, an outer one named before
    /// those it holds.
    fn fix(&mut self, t: &abi::Type, cx: &Context<'a>, site: &Site) -> abi::Type {
        use abi::Type as T;
        let fb = |this: &mut Self, t: &T| Box::new(this.fix(t, cx, site));
        match t {
            T::Union(_) | T::Nullable(..) => match self.symbols.empties(t, cx) {
                (T::Union(arms), undefined, null) => {
                    let arms = self.refold(t, arms, cx);
                    optional(self.union(&arms, cx, site), undefined, null)
                }
                _ => match t {
                    T::Nullable(inner, null) => T::Nullable(fb(self, inner), *null),
                    _ => t.clone(),
                },
            },
            T::Named(r) => {
                if let Some(Target::Decl(_, TypeDecl::Alias(a))) = self.symbols.resolve(&r.path, cx)
                {
                    if instantiated(a) {
                        if let Some((_, body)) = self.symbols.unfold(r, cx) {
                            // The alias names its union of the default
                            // arguments. Of any others it's the use's.
                            let bare = abi::TypeRef {
                                path: r.path.clone(),
                                args: Vec::new(),
                            };
                            let defaults = self.symbols.unfold(&bare, cx).map(|(_, t)| t);
                            let named = Site::alias(&a.name);
                            // As the enum reads them: a parameter still
                            // open is `Any` in both.
                            let same = defaults
                                .is_some_and(|d| self.closed(&d, cx) == self.closed(&body, cx));
                            let site = match same {
                                true => &named,
                                false => site,
                            };
                            return self.fix(&body, cx, site);
                        }
                    }
                }
                T::Named(abi::TypeRef {
                    path: r.path.clone(),
                    args: r.args.iter().map(|a| self.arg(a, cx, site)).collect(),
                })
            }
            T::Vec(e) => T::Vec(fb(self, e)),
            T::VecBox(e) => T::VecBox(fb(self, e)),
            T::Array(e) => T::Array(fb(self, e)),
            T::ArrBox(e) => T::ArrBox(fb(self, e)),
            T::Future(e, err) => T::Future(fb(self, e), err.clone()),
            T::View { mutable, elem } => T::View {
                mutable: *mutable,
                elem: fb(self, elem),
            },
            T::Tuple(ts) => T::Tuple(ts.iter().map(|t| self.fix(t, cx, site)).collect()),
            T::TupleBox(ts) => T::TupleBox(ts.iter().map(|t| self.fix(t, cx, site)).collect()),
            T::Fn(f) => T::Fn(Box::new(abi::FnType {
                params: f.params.iter().map(|t| self.fix(t, cx, site)).collect(),
                result: self.fix(&f.result, cx, site),
                ..(**f).clone()
            })),
            T::Index(m, k, top) => {
                let top = top.as_ref().map(|t| fb(self, t));
                T::Index(fb(self, m), fb(self, k), top)
            }
            T::Lit(_)
            | T::Unit
            | T::Never
            | T::Scalar(_)
            | T::Str
            | T::Buffer
            | T::Any
            | T::ScalarBox(_)
            | T::StrBox
            | T::BigInt
            | T::BigIntBox
            | T::UnitBox => t.clone(),
        }
    }

    /// The enum of a union of `arms`, as they read where it's written.
    fn union(&mut self, arms: &[abi::Type], cx: &Context<'a>, site: &Site) -> abi::Type {
        let given = arms;
        // Arms a type parameter told apart are one.
        let mut arms: Vec<abi::Type> = given.iter().map(|a| self.closed(a, cx)).collect();
        for (open, closed) in given.iter().zip(&arms).filter(|(a, b)| a != b) {
            let at = match &site.owner {
                Some(owner) => format!("{owner}.{}", site.anchor),
                None => site.anchor.clone(),
            };
            let (open, closed) = (print_type(open), print_type(closed));
            let warning = format!("`{at}`: the arm `{open}` of a union reads as `{closed}`");
            if self.rewriting && !self.warnings.contains(&warning) {
                self.warnings.push(warning);
            }
        }
        let mut seen = Vec::new();
        arms.retain(|a| !seen.contains(a) && (seen.push(a.clone()), true).1);
        // A literal alone is the enum of it.
        if let [one] = &arms[..] {
            if !matches!(one, abi::Type::Lit(_)) {
                return self.fix(one, cx, site);
            }
        }
        let key = self.key(&arms, cx);
        let name = match self.rewriting {
            false => {
                let at = (site.clone(), key.clone());
                let lone = matches!(&arms[..], [abi::Type::Lit(_)]);
                self.uses
                    .entry(at)
                    .or_insert_with(|| (spelled(&arms), lone));
                String::new()
            }
            true => self.named[&(site.clone(), key.clone())].clone(),
        };
        let declared = self.aliases.get(&key).is_some_and(|a| a.contains(&name));
        if self.rewriting && declared {
            return abi::Type::named([name]);
        }
        let arms = self.arms(&arms, cx, &site.within());
        if self.rewriting && !self.enums.contains_key(&name) {
            match self.declare(&name, &arms) {
                Some(e) => _ = self.enums.insert(name.clone(), e),
                None => return abi::Type::Any,
            }
        }
        abi::Type::named([name])
    }

    /// What tells the union of `arms`, written in `cx`, from another: its
    /// arms, each path from the root.
    fn key(&self, arms: &[abi::Type], cx: &Context<'a>) -> String {
        let union = abi::Type::Union(arms.to_vec());
        print_type(&self.symbols.absolute(&union, cx, &HashMap::new()))
    }

    /// `t` with each type parameter open in `cx` as `Any`: an enum names
    /// none.
    fn closed(&self, t: &abi::Type, cx: &Context<'a>) -> abi::Type {
        t.map_named(&|r| {
            matches!(self.symbols.resolve(&r.path, cx), Some(Target::TypeParam))
                .then_some(abi::Type::Any)
        })
    }

    fn arms(&mut self, arms: &[abi::Type], cx: &Context<'a>, site: &Site) -> Vec<abi::Type> {
        arms.iter().map(|a| self.fix(a, cx, site)).collect()
    }

    /// The enum `name` of `arms`, each already without a union.
    fn declare(&mut self, name: &str, arms: &[abi::Type]) -> Option<abi::Enum> {
        match ts_gen_abi::union::decl(arms) {
            Ok(mut e) => {
                e.name = name.to_string();
                Some(e)
            }
            Err(why) => {
                if self.rewriting {
                    self.warnings
                        .push(format!("`{name}` reads as `Any`: {why}"));
                }
                None
            }
        }
    }
}
