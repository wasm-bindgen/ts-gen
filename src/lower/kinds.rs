//! Declares every union as an enum, so the IR is left with no `|`: a
//! generator binds one type per declaration, and reads no union by its
//! arms.
//!
//! A union an alias of the source names is the enum of that name. Any
//! other is the enum of where it is written, so that only its owner's
//! declarations name it: no use of another class, interface or function
//! is the same enum, whatever its arms.
//!
//! It is named `<Owner><Use>`, the path to the value, and
//! `<Owner><Method>Result` for what a method gives. Uses of one owner that
//! ask for one name with the same arms are one enum. Where their arms
//! differ none has the name, and a method's parameter is
//! `<Owner><Method><Use>`; beside a declaration of its name an enum takes
//! `Kind`. What is left is named for its arms, and is then the one enum of
//! those arms in the container. A union inside another's arm is no use's
//! own and gives it no name.
//!
//! A name is another's where its words are ([`naming::key`]), which is
//! all a generator that recases the two reads: beside an `interface
//! CfTLSClientAuth` the enum of `Cf`'s `tlsClientAuth` is
//! `CfTlsClientAuthKind`. Only the name of an alias, which the source
//! gives, is compared as it is spelled.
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
use ts_gen_abi::keyed;
use ts_gen_abi::naming::{self, Used};
use ts_gen_abi::resolve::{libs_for, Context, Location, Symbols, Target, TypeDecl};
use ts_gen_abi::text::print_type;

use super::names;

/// Where a union is written: the class, interface or function, and the
/// property, parameter or callable.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct Site {
    owner: Option<String>,
    /// The method a parameter is one of.
    member: Option<String>,
    anchor: String,
    /// A union alias's own: its name is the alias's.
    alias: bool,
    role: Role,
    /// Inside another union of the use, which is the one the use names.
    nested: bool,
    /// Where it is as the source writes it, which a warning says:
    /// `Owner.member`, and a parameter after its callable
    /// (`Owner.member.param`).
    at: String,
    /// The JS names the site is written with, for the doc of its enum.
    said: Said,
}

/// The name the source writes for what the IR names `name`.
fn source<'n>(meta: &'n abi::Meta, name: &'n str) -> &'n str {
    let renamed = meta.attrs.js.iter().find_map(|e| match e {
        abi::JsEntry::Name(js) => Some(js.as_str()),
        _ => None,
    });
    renamed.unwrap_or(name)
}

/// `Owner.member`, or the one name of a use that is its own owner.
fn located(owner: Option<&str>, anchor: &str) -> String {
    match owner {
        Some(owner) if owner != anchor => format!("{owner}.{anchor}"),
        _ => anchor.to_string(),
    }
}

/// The JS names of a [`Site`], as its owner, member and anchor are before
/// they're cased for a name. Prose only: it tells no site from another,
/// so it never splits the uses one enum serves.
#[derive(Clone, Debug, Default)]
struct Said {
    owner: Option<String>,
    member: Option<String>,
    anchor: String,
    /// A parameter, of `member` or of the function `owner`.
    param: bool,
}

impl PartialEq for Said {
    fn eq(&self, _: &Said) -> bool {
        true
    }
}

impl Eq for Said {}

impl std::hash::Hash for Said {
    fn hash<H: std::hash::Hasher>(&self, _: &mut H) {}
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
            member: None,
            anchor: names::pascal(anchor),
            alias: false,
            role: Role::Value,
            nested: false,
            said: Said {
                owner: owner.map(String::from),
                member: None,
                anchor: anchor.to_string(),
                param: false,
            },
            at: located(owner, anchor),
        }
    }

    /// The site, which the source writes as `anchor` of `owner`.
    fn wrote(self, owner: Option<&str>, anchor: &str) -> Site {
        Site {
            at: located(owner, anchor),
            ..self
        }
    }

    /// The doc of the enum a union written here declares: where it's
    /// written, in its JS names.
    fn doc(&self) -> String {
        let Said {
            owner,
            member,
            anchor,
            param,
        } = &self.said;
        let at = match (owner, member, self.role, param) {
            (_, _, Role::Own, _) => format!("What `{anchor}` returns"),
            (Some(o), _, Role::Result, _) => format!("What `{o}.{anchor}` returns"),
            (Some(o), Some(m), Role::Value, _) => format!("The `{anchor}` argument of `{o}.{m}`"),
            (Some(o), None, Role::Value, true) => format!("The `{anchor}` argument of `{o}`"),
            (Some(o), None, Role::Value, false) => format!("A value of `{o}.{anchor}`"),
            (None, ..) => format!("A union written in `{anchor}`"),
        };
        match self.nested {
            true => format!("Part of a union: {}.", lower_first(&at)),
            false => format!("{at}."),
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

    /// The parameter `name` of the method `member`.
    fn param(owner: Option<&str>, member: Option<&str>, name: &str) -> Site {
        let mut site = Site {
            member: member.map(names::pascal),
            ..Site::new(owner, name)
        };
        site.said.member = member.map(String::from);
        site.said.param = true;
        site
    }

    /// The names it asks for, the first it can have being its union's.
    /// `lone` is of a literal alone, which is no kind of its use.
    fn wanted(&self, lone: bool) -> Vec<String> {
        if self.nested {
            return Vec::new();
        }
        if self.alias {
            return vec![self.anchor.clone()];
        }
        let kinds = |names: Vec<String>| match lone {
            true => Vec::new(),
            false => names.iter().map(|n| kind(n)).collect(),
        };
        let Some(owned) = self.owned() else {
            return kinds(vec![self.anchor.clone()]);
        };
        let mut names = match (&self.owner, &self.member) {
            (Some(owner), Some(member)) => {
                vec![owned, format!("{owner}{member}{}", self.anchor)]
            }
            _ => vec![owned],
        };
        names.extend(kinds(names.clone()));
        names
    }

    fn alias(name: &str) -> Site {
        Site {
            owner: None,
            member: None,
            anchor: name.to_string(),
            alias: true,
            role: Role::Value,
            nested: false,
            at: name.to_string(),
            said: Said {
                anchor: name.to_string(),
                ..Said::default()
            },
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
}

/// `What x returns` → `what x returns`.
fn lower_first(s: &str) -> String {
    let mut chars = s.chars();
    match chars.next() {
        Some(c) => c.to_lowercase().chain(chars).collect(),
        None => String::new(),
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
/// for a warning, with each union an enum is named for where it's
/// written, as it's written there: a warning of the enum says the
/// union.
pub(super) fn name_unions(
    ir: &mut abi::Ir,
    libs: &[abi::Ir],
) -> (Vec<String>, HashMap<Location, String>) {
    let snapshot = ir.clone();
    let with = libs_for(&snapshot, libs).unwrap_or_default();
    let symbols = Symbols::with_libs(&snapshot, &with);
    let mut spelled = HashSet::new();
    declared(&snapshot.items, &mut spelled);
    for lib in libs {
        declared(&lib.items, &mut spelled);
    }
    let mut pass = Pass {
        symbols: &symbols,
        taken: spelled.iter().collect(),
        spelled,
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
        written: HashMap::new(),
        warnings: Vec::new(),
    };
    pass.seed(&snapshot.items, &Context::default());
    pass.container(&snapshot.items, &mut ir.items, &Context::default());
    ir.items.extend(pass.root.drain(..).map(abi::Decl::Enum));
    let Pass {
        mut warnings,
        mut taken,
        aliased,
        written,
        ..
    } = pass;
    let mut made = HashSet::new();
    declared(&ir.items, &mut made);
    taken.extend(made);
    warnings.extend(super::tops::state(ir, libs, &aliased, taken));
    (warnings, written)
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
pub(super) fn instantiated(a: &abi::Alias) -> bool {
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
    use ts_gen_abi::naming::{arm_word, enum_name};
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
        let name = (arm_word(a), other);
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
    /// Every name a path could mean ([`declared`]), by its words: what
    /// a name that is made up can't be.
    taken: Used,
    /// The same as each is spelled, which an alias's own name is told
    /// from: the source gives it, beside another of its words too.
    spelled: HashSet<String>,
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
    /// The union each enum of a use is named for, as the use writes it.
    written: HashMap<Location, String>,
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

    /// A name for each union of each site: the first of the names it asks
    /// for ([`Site::wanted`]) that no declaration has and that no use of
    /// other arms asks for beside it, and otherwise the name of its arms.
    /// A name is had, and asked for, by its words. An alias's own is the
    /// source's, so it is compared as it is spelled, and given first.
    fn assign(&mut self) -> HashMap<(Site, String), String> {
        let uses: Vec<(&Site, &String, &(String, bool))> =
            self.uses.iter().map(|((s, k), c)| (s, k, c)).collect();
        // A literal alone is named for itself, and is no kind of its use.
        let wanted: Vec<Vec<String>> = uses.iter().map(|(s, _, c)| s.wanted(c.1)).collect();
        let tiers = wanted.iter().map(Vec::len).max().unwrap_or(0);
        let mut names: Vec<Option<String>> = vec![None; uses.len()];
        // The arms each name given is the enum of, and the name as it is
        // spelled, by its words.
        let mut given: HashMap<String, (&str, String)> = HashMap::new();
        let aliases = || uses.iter().enumerate().filter(|(_, (site, ..))| site.alias);
        for (i, (_, key, _)) in aliases() {
            let Some(name) = wanted[i].first() else {
                continue;
            };
            let asks = |(j, (_, k, _)): &(usize, &(&Site, &String, &(String, bool)))| {
                wanted[*j].first() == Some(name) && k != key
            };
            let free = !matches!(name.as_str(), "Kind" | "Result") && !self.spelled.contains(name);
            if free && !aliases().any(|other| asks(&other)) {
                given
                    .entry(naming::key(name))
                    .or_insert((key, name.clone()));
                names[i] = Some(name.clone());
            }
        }
        for tier in 0..tiers {
            // The arms that ask for each name, those of more than a literal
            // first: a literal alone yields the name to them, since the
            // use's other values name the use.
            let mut claims: HashMap<String, [Vec<&str>; 2]> = HashMap::new();
            let asking = |names: &[Option<String>], i: usize| match (&names[i], uses[i].0.alias) {
                (None, false) => wanted[i].get(tier),
                _ => None,
            };
            for (i, (_, key, contents)) in uses.iter().enumerate() {
                if let Some(name) = asking(&names, i) {
                    let keys =
                        &mut claims.entry(naming::key(name)).or_default()[contents.1 as usize];
                    if !keys.contains(&key.as_str()) {
                        keys.push(key);
                    }
                }
            }
            for (i, (_, key, contents)) in uses.iter().enumerate() {
                let Some(name) = asking(&names, i) else {
                    continue;
                };
                let words = naming::key(name);
                let free = !matches!(name.as_str(), "Kind" | "Result")
                    && !self.taken.contains(name)
                    && given.get(&words).is_none_or(|(k, _)| k == key);
                let [more, lone] = &claims[&words];
                let only = match contents.1 {
                    false => more.len() == 1,
                    true => more.is_empty() && lone.len() == 1,
                };
                if only && free {
                    // Uses of the same arms are one enum, as the first
                    // spells it.
                    let (_, name) = given.entry(words).or_insert((key, name.clone()));
                    names[i] = Some(name.clone());
                }
            }
        }
        // The enum of each arms named for them. A literal alone is named
        // for the value it is of too, since the literal alone is a word of
        // any meaning (`ModeByob`): for its own, so that no other use of
        // the literal names it.
        let mut spelled: HashMap<(&str, Option<&str>), String> = HashMap::new();
        for (i, (site, key, contents)) in uses.iter().enumerate() {
            if names[i].is_some() {
                continue;
            }
            let value = site.role == Role::Value && !site.nested && !site.alias;
            let of = (contents.1 && value).then_some(site.anchor.as_str());
            if !spelled.contains_key(&(key.as_str(), of)) {
                let contents = format!("{}{}", of.unwrap_or_default(), contents.0);
                let name = names::unique(&contents, |name| {
                    let given = given.get(&naming::key(name));
                    self.taken.contains(name) || given.is_some_and(|(k, _)| k != key)
                });
                let (_, name) = given.entry(naming::key(&name)).or_insert((key, name));
                spelled.insert((key, of), name.clone());
            }
            names[i] = Some(spelled[&(key.as_str(), of)].clone());
        }
        let mut out = HashMap::new();
        for (i, (site, key, _)) in uses.iter().enumerate() {
            out.insert(((*site).clone(), (*key).clone()), names[i].clone().unwrap());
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
                let wrote = source(&c.meta, &c.name);
                let site = Site::new(None, &c.name).wrote(None, wrote);
                let mut out = c.clone();
                out.tparams = self.tparams(&c.tparams, &site, &inner);
                for r in out.extends.iter_mut().chain(&mut out.implements) {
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
                    .map(|m| self.member(m, Some((&c.name, wrote)), &inner))
                    .collect();
                abi::Decl::Class(out)
            }
            abi::Decl::Enum(e) => {
                let wrote = source(&e.meta, &e.name);
                let site = Site::new(None, &e.name).wrote(None, wrote);
                let mut out = e.clone();
                for t in out.arms.iter_mut().flat_map(|a| &mut a.payload) {
                    *t = self.fix(t, cx, &site);
                }
                out.members = e
                    .members
                    .iter()
                    .map(|m| self.member(m, Some((&e.name, wrote)), cx))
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
                let site = Site::new(None, &a.name).wrote(None, source(&a.meta, &a.name));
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

    /// `m` with its unions declared, a member of `owner`: its name in the
    /// IR, and as the source writes it.
    fn member(
        &mut self,
        m: &'a abi::Member,
        owner: Option<(&str, &str)>,
        cx: &Context<'a>,
    ) -> abi::Member {
        let inner = cx.with_tparams(&m.tparams);
        let name = match &m.kind {
            abi::MemberKind::New(n) => n.as_deref().unwrap_or("new"),
            abi::MemberKind::Method(n)
            | abi::MemberKind::Get(n)
            | abi::MemberKind::Set(n)
            | abi::MemberKind::Const(n, _) => n,
        };
        let wrote = source(&m.meta, name);
        let (owner, of) = owner.unzip();
        let property = matches!(m.kind, abi::MemberKind::Get(_) | abi::MemberKind::Set(_));
        // The names a doc says are the source's: `connect` of `_connect`.
        let says = |mut site: Site| {
            if site.said.anchor == name {
                site.said.anchor = wrote.to_string();
            }
            if site.said.owner.as_deref() == Some(name) && owner.is_none() {
                site.said.owner = Some(wrote.to_string());
            }
            if site.said.member.as_deref() == Some(name) {
                site.said.member = Some(wrote.to_string());
            }
            site
        };
        let own = says(Site::new(owner, name)).wrote(of, wrote);
        // A constructor's parameter is an argument of `new Owner`, but one
        // that fills a field of the object it makes is the field's value:
        // an object constructor is the generator's, and no one wrote it.
        let constructor = matches!(m.kind, abi::MemberKind::New(_));
        let fills = m.meta.attrs.js.iter().find_map(|e| match e {
            abi::JsEntry::Object(abi::Expr::Fill { fields, .. }) => Some(fields),
            _ => None,
        });
        let filled = |param: &str| {
            fills?.iter().find_map(|(field, value)| match value {
                abi::Expr::Ref { path, call: None } if path.len() == 1 && path[0] == param => {
                    Some(field.as_str())
                }
                _ => None,
            })
        };
        let mut out = m.clone();
        out.tparams = self.tparams(&m.tparams, &own, &inner);
        for p in &mut out.params {
            let site = match property {
                true => own.clone(),
                // A function is the owner of its parameters.
                false => {
                    let method = matches!(m.kind, abi::MemberKind::Method(_));
                    let member = owner.filter(|_| method).map(|_| name);
                    let mut site = says(Site::param(owner.or(Some(name)), member, &p.name));
                    if let (true, Some(of)) = (constructor, site.said.owner.as_mut()) {
                        match filled(&p.name) {
                            Some(field) => {
                                site.said.anchor = field.to_string();
                                site.said.param = false;
                                // A union inside the type of a parent's
                                // field is the enum the parent's property
                                // names: a list of another is no list of
                                // it. One the type is itself keeps the
                                // heir's enum, which holds its arms.
                                let parent = owner
                                    .filter(|_| !self.whole(&p.ty, &inner))
                                    .and_then(|o| self.declarer(o, field, &inner));
                                if let Some((class, wrote, property)) = parent {
                                    site.owner = Some(names::pascal(class));
                                    site.anchor = names::pascal(property);
                                    *of = wrote.to_string();
                                }
                            }
                            None => *of = format!("new {of}"),
                        }
                    }
                    let at = of.into_iter().chain([wrote, &p.name]);
                    Site {
                        at: at.collect::<Vec<_>>().join("."),
                        ..site
                    }
                }
            };
            p.ty = self.fix(&p.ty, &inner, &site);
        }
        let result = match property {
            true => own,
            false => says(Site::result(owner, name)).wrote(of, wrote),
        };
        out.result = self.fix(&m.result, &inner, &result);
        out
    }

    /// Whether `t` is a union itself, under its empties, and not a type
    /// that holds one.
    fn whole(&self, t: &abi::Type, cx: &Context<'a>) -> bool {
        match bare(t) {
            abi::Type::Union(_) => true,
            abi::Type::Named(r) => matches!(
                self.symbols.resolve(&r.path, cx),
                Some(Target::Decl(_, TypeDecl::Alias(a))) if instantiated(a)
            ),
            _ => false,
        }
    }

    /// The parent that declares the property `field` of `owner`, which
    /// declares none itself, with the name the source writes for it and
    /// the property's in the IR. Only one beside `owner`, whose enums are
    /// declared where `owner`'s are.
    fn declarer(
        &self,
        owner: &str,
        field: &str,
        cx: &Context<'a>,
    ) -> Option<(&'a str, &'a str, &'a str)> {
        let sym = self.symbols;
        let property = |c: &'a abi::Class| {
            c.members.iter().find_map(|m| match &m.kind {
                abi::MemberKind::Get(n) if keyed::slot(m).as_deref() == Some(field) => {
                    Some(n.as_str())
                }
                _ => None,
            })
        };
        let own = abi::Path::new([owner.to_string()]);
        if let Some((_, TypeDecl::Class(c))) = sym.resolve_decl(&own, cx) {
            if property(c).is_some() {
                return None;
            }
        }
        let root = Context::default();
        for path in keyed::ancestors(sym, &own, cx) {
            let Some((at, TypeDecl::Class(c))) = sym.resolve_decl(&path, &root) else {
                continue;
            };
            let Some(property) = property(c) else {
                continue;
            };
            let beside = sym.lib_of(&path, &root).is_none()
                && (at.module.clone(), at.path[..at.path.len() - 1].to_vec()) == scope(cx);
            return beside.then(|| (c.name.as_str(), source(&c.meta, &c.name), property));
        }
        None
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
            e.name = self.taken.declare(&e.name);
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
                    let named = self.union(&arms, cx, site);
                    self.wrote(&named, bare(t), cx);
                    optional(named, undefined, null)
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
                            let fixed = self.fix(&body, cx, site);
                            self.wrote(&fixed, t, cx);
                            return fixed;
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

    /// `named` is what the union `written` in `cx` is: where that is an
    /// enum a use of the container declares, it is named for `written`,
    /// an alias's own enum being named for the alias.
    fn wrote(&mut self, named: &abi::Type, written: &abi::Type, cx: &Context<'a>) {
        let abi::Type::Named(r) = bare(named) else {
            return;
        };
        let ([name], abi::Base::Lexical) = (r.path.segments.as_slice(), &r.path.base) else {
            return;
        };
        if self.rewriting && self.enums.contains_key(name) {
            let (module, mut path) = scope(cx);
            path.push(name.clone());
            self.written
                .insert(Location { module, path }, print_type(written));
        }
    }

    /// The enum of a union of `arms`, as they read where it's written.
    fn union(&mut self, arms: &[abi::Type], cx: &Context<'a>, site: &Site) -> abi::Type {
        let given = arms;
        // Arms a type parameter told apart are one.
        let mut arms: Vec<abi::Type> = given.iter().map(|a| self.closed(a, cx)).collect();
        for (open, closed) in given.iter().zip(&arms).filter(|(a, b)| a != b) {
            let at = &site.at;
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
                Some(mut e) => {
                    e.meta.doc.get_or_insert_with(|| site.doc());
                    self.enums.insert(name.clone(), e);
                }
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
        t.map(&|t| match t {
            abi::Type::Named(r) => {
                matches!(self.symbols.resolve(&r.path, cx), Some(Target::TypeParam))
                    .then_some(abi::Type::Any)
            }
            // A lookup by a parameter has no key once the parameter is
            // `Any`: it is `Any` whole.
            abi::Type::Index(m, k, _) => {
                let open = self.closed(m, cx) != **m || self.closed(k, cx) != **k;
                open.then_some(abi::Type::Any)
            }
            _ => None,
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
