//! What a lowered IR is held to that a generated case doesn't state: a
//! real declaration file is the only input large enough to break it.
//!
//! No class extends itself, a declaration's name is an identifier, every
//! declaration is the source's or is named by another, and a property is
//! written as it's read.

use std::collections::{BTreeMap, HashMap, HashSet};

use ts_gen_abi::ir::*;
use ts_gen_abi::key::{Keyed, Keys};
use ts_gen_abi::resolve::{Context, Location, Symbols, Target};

use crate::oracle::front::{js_name, Sib};

/// One thing wrong: where, and what.
pub(crate) type Wrong = (String, String);

/// A type declaration of the IR, with where it is.
struct Declared<'a> {
    at: Location,
    decl: &'a Decl,
}

fn declared<'a>(
    items: &'a [Decl],
    module: Option<&str>,
    path: &mut Vec<String>,
    out: &mut Vec<Declared<'a>>,
) {
    for decl in items {
        let name = match decl {
            Decl::Namespace(n) => {
                path.push(n.name.clone());
                declared(&n.items, module, path, out);
                path.pop();
                continue;
            }
            Decl::Module(m) => {
                declared(&m.items, Some(&m.spec), &mut Vec::new(), out);
                continue;
            }
            Decl::Member(_) => continue,
            Decl::Class(c) => &c.name,
            Decl::Enum(e) => &e.name,
            Decl::Alias(a) => &a.name,
        };
        let mut path = path.clone();
        path.push(name.clone());
        let module = module.map(str::to_string);
        out.push(Declared {
            at: Location { module, path },
            decl,
        });
    }
}

fn spelled(at: &Location) -> String {
    let path = at.path.join(".");
    match &at.module {
        Some(spec) => format!("\"{spec}\".{path}"),
        None => path,
    }
}

fn identifier(name: &str) -> bool {
    let mut chars = name.chars();
    let first = |c: char| c.is_alphabetic() || c == '_' || c == '$';
    chars.next().is_some_and(first) && chars.all(|c| first(c) || c.is_numeric())
}

/// What the IR is read against of the `.d.ts` it was lowered from.
#[derive(Default)]
pub(crate) struct Source {
    /// The names it declares, at any depth.
    names: HashSet<String>,
    /// The properties it writes as a `set` accessor, each with its
    /// interface or class: the accessor's type is the source's to choose.
    accessors: HashSet<(String, String)>,
}

impl Source {
    /// Reads a `.d.ts` by its words, outside its comments: a name is the
    /// word after a keyword that declares one, and an accessor the word
    /// between `set` and a `(`.
    pub(crate) fn read(&mut self, text: &str) {
        let mut code = String::with_capacity(text.len());
        let mut rest = text;
        while let Some(start) = rest.find("/*") {
            code.push_str(&rest[..start]);
            code.push(' ');
            rest = rest[start..]
                .split_once("*/")
                .map_or("", |(_, after)| after);
        }
        code.push_str(rest);
        let lines = code.lines().filter(|l| !l.trim_start().starts_with("//"));
        let text = lines.collect::<Vec<_>>().join("\n");
        const DECLARES: &[&str] = &[
            "interface",
            "class",
            "type",
            "enum",
            "namespace",
            "module",
            "var",
            "const",
            "let",
            "function",
        ];
        let word = |c: char| c.is_alphanumeric() || c == '_' || c == '$';
        let (mut before, mut owner, mut rest) = ("", "", text.as_str());
        while let Some(start) = rest.find(word) {
            let (gap, from) = rest.split_at(start);
            let end = from.find(|c| !word(c)).unwrap_or(from.len());
            let (w, after) = from.split_at(end);
            let follows = !gap.is_empty() && gap.chars().all(char::is_whitespace);
            if follows && DECLARES.contains(&before) {
                self.names.insert(w.to_string());
                if matches!(before, "interface" | "class") {
                    owner = w;
                }
            }
            if follows && before == "set" && after.starts_with('(') {
                self.accessors.insert((owner.to_string(), w.to_string()));
            }
            (before, rest) = (w, after);
        }
    }
}

/// The declarations the IR's own types and templates name.
struct Named<'a> {
    symbols: &'a Symbols<'a>,
    by_name: HashMap<&'a str, Vec<Location>>,
    /// What is named by the declaration being read, or by a member of
    /// no declaration.
    named: HashSet<Location>,
    /// What each declaration names.
    by: HashMap<Location, HashSet<Location>>,
}

impl<'a> Named<'a> {
    fn path(&mut self, path: &Path, cx: &Context<'_>) {
        if let Some(Target::Decl(at, _)) = self.symbols.resolve(path, cx) {
            self.named.insert(at.clone());
        }
    }

    fn ty(&mut self, t: &Type, cx: &Context<'_>) {
        t.walk(&mut |t| match t {
            Type::Named(r) => self.path(&r.path, cx),
            Type::Future(_, e) => self.path(e, cx),
            Type::Fn(f) => f.throws.iter().for_each(|e| self.path(e, cx)),
            _ => {}
        });
    }

    fn tparams(&mut self, ps: &[TypeParam], cx: &Context<'_>) {
        for p in ps {
            match &p.bound {
                Some(Bound::Subtype(t) | Bound::KeyOf(t)) => self.ty(t, cx),
                Some(Bound::In(ts)) => ts.iter().for_each(|t| self.ty(t, cx)),
                None => {}
            }
            p.default.iter().for_each(|t| self.ty(t, cx));
        }
    }

    /// A template names a declaration by a path of JS names, which isn't
    /// resolved: every declaration of that name is taken as named.
    fn expr(&mut self, e: &Expr) {
        match e {
            Expr::Lit(_) => {}
            Expr::Ref { path, call } => {
                for name in path {
                    let all = self.by_name.get(name.as_str());
                    self.named.extend(all.into_iter().flatten().cloned());
                }
                call.iter().flatten().for_each(|e| self.expr(e));
            }
            Expr::Array(es) => es.iter().for_each(|e| self.expr(e)),
        }
    }

    fn meta(&mut self, meta: &Meta, cx: &Context<'_>) {
        let telems = |named: &mut Self, ts: &[Telem]| {
            for t in ts {
                match t {
                    Telem::Fill { fields, .. } => fields.iter().for_each(|(_, e)| named.expr(e)),
                    Telem::Expr(e) => named.expr(e),
                    _ => {}
                }
            }
        };
        for entry in &meta.attrs.js {
            match entry {
                JsEntry::Class(preds) => preds.iter().for_each(|p| self.path(&p.class, cx)),
                JsEntry::Args(ts) | JsEntry::Super(ts) => telems(self, ts),
                JsEntry::Let(_, e) | JsEntry::Cancel(e) => self.expr(e),
                _ => {}
            }
        }
    }

    fn member(&mut self, m: &Member, cx: &Context<'_>) {
        let cx = cx.with_tparams(&m.tparams);
        self.tparams(&m.tparams, &cx);
        self.meta(&m.meta, &cx);
        m.params.iter().for_each(|p| self.ty(&p.ty, &cx));
        self.ty(&m.result, &cx);
        m.throws.iter().for_each(|e| self.path(e, &cx));
    }

    fn items(&mut self, items: &[Decl], cx: &Context<'_>) {
        for d in items {
            let name = match d {
                Decl::Namespace(n) => {
                    let mut cx = cx.clone();
                    cx.namespace.push(&n.name);
                    self.items(&n.items, &cx);
                    continue;
                }
                Decl::Module(m) => {
                    let cx = Context {
                        module: Some(&m.spec),
                        ..Context::default()
                    };
                    self.items(&m.items, &cx);
                    continue;
                }
                Decl::Member(m) => {
                    self.member(m, cx);
                    continue;
                }
                Decl::Class(c) => &c.name,
                Decl::Enum(e) => &e.name,
                Decl::Alias(a) => &a.name,
            };
            let outer = std::mem::take(&mut self.named);
            match d {
                Decl::Class(c) => {
                    let cx = cx.with_class(c);
                    self.tparams(&c.tparams, &cx);
                    for parent in &c.extends {
                        self.path(&parent.path, &cx);
                        parent.args.iter().for_each(|t| self.ty(t, &cx));
                    }
                    for (key, row) in c.assoc.iter().flat_map(|a| &a.rows) {
                        self.ty(key, &cx);
                        self.ty(row, &cx);
                    }
                    c.members.iter().for_each(|m| self.member(m, &cx));
                }
                Decl::Enum(e) => {
                    e.extends.iter().for_each(|p| self.path(p, cx));
                    for arm in &e.arms {
                        self.meta(&arm.meta, cx);
                        arm.payload.iter().for_each(|t| self.ty(t, cx));
                    }
                    e.members.iter().for_each(|m| self.member(m, cx));
                }
                Decl::Alias(a) => {
                    let cx = cx.with_tparams(&a.tparams);
                    self.tparams(&a.tparams, &cx);
                    self.ty(&a.ty, &cx);
                }
                _ => {}
            }
            let own = std::mem::replace(&mut self.named, outer);
            let mut path: Vec<String> = cx.namespace.iter().map(|n| n.to_string()).collect();
            path.push(name.clone());
            let module = cx.module.map(str::to_string);
            self.by.insert(Location { module, path }, own);
        }
    }
}

/// What a declaration extends, each where it is.
fn parents(d: &Declared<'_>, symbols: &Symbols<'_>) -> Vec<Location> {
    let cx = d.at.context();
    let resolve = |path: &Path, cx: &Context<'_>| match symbols.resolve(path, cx) {
        Some(Target::Decl(at, _)) => Some(at.clone()),
        _ => None,
    };
    match d.decl {
        Decl::Class(c) => {
            let cx = cx.with_class(c);
            let parents = c.extends.iter();
            parents.filter_map(|p| resolve(&p.path, &cx)).collect()
        }
        Decl::Enum(e) => e.extends.iter().filter_map(|p| resolve(p, &cx)).collect(),
        _ => Vec::new(),
    }
}

/// Each declaration that extends itself, with the declarations it goes
/// through to do so.
fn cycles(all: &[Declared<'_>], symbols: &Symbols<'_>, out: &mut Vec<Wrong>) {
    let parents: HashMap<&Location, Vec<Location>> =
        all.iter().map(|d| (&d.at, parents(d, symbols))).collect();
    for d in all {
        // The shortest way back, breadth first.
        let mut from: HashMap<&Location, &Location> = HashMap::new();
        let mut todo = std::collections::VecDeque::from([&d.at]);
        let mut back = None;
        while let (Some(at), None) = (todo.pop_front(), back) {
            for parent in parents.get(at).into_iter().flatten() {
                if *parent == d.at {
                    back = Some(at);
                    break;
                }
                if !from.contains_key(parent) {
                    from.insert(parent, at);
                    todo.push_back(parent);
                }
            }
        }
        let Some(mut at) = back else { continue };
        let mut through = Vec::new();
        while *at != d.at {
            through.push(format!("`{}`", spelled(at)));
            at = from[at];
        }
        through.reverse();
        let what = match through.is_empty() {
            true => "extends itself".to_string(),
            false => format!("extends itself, through {}", through.join(", ")),
        };
        out.push((spelled(&d.at), what));
    }
}

/// The name of each declaration isn't empty, and is an identifier: one
/// the producer names for where it's written is named as the source could.
fn names(all: &[Declared<'_>], out: &mut Vec<Wrong>) {
    for d in all {
        let name = d.at.path.last().map_or("", String::as_str);
        if name.is_empty() {
            out.push((spelled(&d.at), "a declaration has no name".into()));
        } else if !identifier(name) {
            let what = "a declaration's name isn't an identifier";
            out.push((spelled(&d.at), what.into()));
        }
    }
}

/// A declaration that is there for no one: the source declares nothing
/// of its name, and nothing names it but a declaration that is there for
/// no one either.
fn orphans(ir: &Ir, all: &[Declared<'_>], symbols: &Symbols<'_>, source: &Source) -> Vec<Wrong> {
    let mut by_name: HashMap<&str, Vec<Location>> = HashMap::new();
    for d in all {
        if let Some(name) = d.at.path.last() {
            by_name.entry(name).or_default().push(d.at.clone());
        }
    }
    let mut named = Named {
        symbols,
        by_name,
        named: HashSet::new(),
        by: HashMap::new(),
    };
    named.items(&ir.items, &Context::default());
    let stands = |d: &&Declared<'_>| {
        let js = match d.decl {
            Decl::Class(c) => c.meta.attrs.js.rename(),
            Decl::Enum(e) => e.meta.attrs.js.rename(),
            Decl::Alias(a) => a.meta.attrs.js.rename(),
            _ => None,
        };
        let name = d.at.path.last().map_or("", String::as_str);
        source.names.contains(name) || js.is_some_and(|js| source.names.contains(js))
    };
    let mut held: HashSet<&Location> = named.named.iter().collect();
    held.extend(all.iter().filter(stands).map(|d| &d.at));
    let mut todo: Vec<&Location> = held.iter().copied().collect();
    while let Some(at) = todo.pop() {
        for next in named.by.get(at).into_iter().flatten() {
            if held.insert(next) {
                todo.push(next);
            }
        }
    }
    let mut out = Vec::new();
    for d in all.iter().filter(|d| !held.contains(&d.at)) {
        let kind = match d.decl {
            Decl::Class(c) if c.kind == ClassKind::Class => "a class",
            Decl::Class(_) => "an interface",
            Decl::Enum(_) => "an enum",
            _ => "an alias",
        };
        let what = format!("{kind} nothing names, which the source doesn't declare");
        out.push((spelled(&d.at), what));
    }
    out
}

/// CONVENTIONS.md, "Writes": a setter takes its property's type, less
/// the `undefined` it writes by not being called. That is of a property
/// with one setter: a union's has one for each arm, and an accessor the
/// source writes takes what the source says. By default a getter's `T?`
/// doesn't say whether the type admits `null`, so its setter is `T` or
/// `T!`.
fn setters(keys: &Keys<'_>, source: &Source, strict: bool, out: &mut Vec<Wrong>) {
    let sib = Sib::of(keys, strict);
    let members = keys.members();
    // A property's getter and setter are one owner's, or one scope's.
    let place = |k: &Keyed<'_>| {
        let owner = k.owner.map_or(0, |c| std::ptr::from_ref(c) as usize);
        let scope = format!("{:?}.{}", k.cx.module, k.cx.namespace.join("."));
        (
            owner,
            scope,
            k.member.is_static,
            js_name(k.member).to_string(),
        )
    };
    let mut properties: BTreeMap<_, (Vec<&Keyed<'_>>, Vec<&Keyed<'_>>)> = BTreeMap::new();
    for k in &members {
        match &k.member.kind {
            MemberKind::Get(_) => properties.entry(place(k)).or_default().0.push(k),
            MemberKind::Set(_) => properties.entry(place(k)).or_default().1.push(k),
            _ => {}
        }
    }
    for (get, set) in properties.into_values() {
        let ([get], [set]) = (get.as_slice(), set.as_slice()) else {
            continue;
        };
        let owner = set.owner.map_or("", |c| c.name.as_str());
        let accessor = (owner.to_string(), js_name(set.member).to_string());
        if source.accessors.contains(&accessor) {
            continue;
        }
        if let Some((read, written, want)) = sib.written(get, set, None) {
            let what =
                format!("a property read as `{read}` is written as `{written}`, not `{want}`");
            out.push((set.key.clone(), what));
        }
    }
}

/// Everything wrong with the shape of `ir`, which is with `libs` and was
/// lowered from `source`.
pub(crate) fn check(ir: &Ir, libs: &[&Ir], source: &Source, strict: bool) -> Vec<Wrong> {
    let mut all = Vec::new();
    declared(&ir.items, None, &mut Vec::new(), &mut all);
    let keys = Keys::with_libs(ir, libs);
    let mut out = Vec::new();
    cycles(&all, &keys.symbols, &mut out);
    names(&all, &mut out);
    out.extend(orphans(ir, &all, &keys.symbols, source));
    setters(&keys, source, strict, &mut out);
    out
}

#[cfg(test)]
mod tests {
    use ts_gen_abi::text;

    use super::*;

    fn wrong(ir: &str, source: &str) -> Vec<Wrong> {
        let ir = text::parse(&format!("ir 1;\n{ir}")).unwrap();
        let mut read = Source::default();
        read.read(source);
        check(&ir, &[], &read, false)
    }

    #[test]
    fn a_cycle_is_found_with_its_way_back() {
        let found = wrong(
            "class A extends A {}\nclass B extends C {}\nclass C extends B {}\nclass D extends B {}",
            "class A {} class B {} class C {} class D {}",
        );
        let found: Vec<(&str, &str)> = found.iter().map(|(a, w)| (&**a, &**w)).collect();
        assert_eq!(
            found,
            [
                ("A", "extends itself"),
                ("B", "extends itself, through `C`"),
                ("C", "extends itself, through `B`"),
            ]
        );
    }

    #[test]
    fn an_orphan_is_neither_named_nor_the_sources() {
        let ir = "interface Named {}\ninterface Stub { get x(): Inner; }\ninterface Inner {}\n\
                  interface Source { get y(): Held; }\ninterface Held {}\n\
                  enum Kind { @js(\"a\") A; }\nnamespace N { interface Inner {} }\n\
                  f(x: Named, y: N.Inner);";
        let found = wrong(ir, "interface Source {}");
        let at: Vec<&str> = found.iter().map(|(at, _)| at.as_str()).collect();
        assert_eq!(at, ["Stub", "Inner", "Kind"]);
        assert!(
            found[0].1.starts_with("an interface nothing names"),
            "{found:?}"
        );
    }

    #[test]
    fn a_name_is_an_identifier() {
        let found = wrong(
            "interface \"Promise{a:b}\" {}\nf(x: .\"Promise{a:b}\");",
            "",
        );
        assert_eq!(found.len(), 1, "{found:?}");
        assert_eq!(found[0].1, "a declaration's name isn't an identifier");
    }

    #[test]
    fn a_property_is_written_as_its_read() {
        let ir = "class A {}\ninterface P {\n  get d(): A?;\n  set d(value: A);\n\
                  get e(): A?;\n  set e(value: A!);\n\
                  get g(): A?;\n  set g(value: A?);\n\
                  get n(): A!;\n  set n(value: A);\n\
                  get u(): U;\n  set u(value: A);\n\
                  @js(name = \"u\", args = (\"t\"))\n  set uT();\n\
                  get style(): A;\n  set style(value: str);\n}\n\
                  enum U { A(A); @js(\"t\") T; }";
        let source = "class A {} enum U {}\n\
                      interface P { d?: A; e?: A | null; g?: A | null; n: A | null; u: A | \"t\";\n\
                      get style(): A;\n  set style(text: string);\n}";
        // By default `A?` is read of either empty, so the setter may write `null`.
        let found: Vec<(String, String)> = wrong(ir, source);
        let found: Vec<(&str, &str)> = found.iter().map(|(a, w)| (&**a, &**w)).collect();
        assert_eq!(
            found,
            [
                (
                    "P#set:g(A?)",
                    "a property read as `.A?` is written as `.A?`, not `.A` or `.A!`"
                ),
                (
                    "P#set:n(A)",
                    "a property read as `.A!` is written as `.A`, not `.A!`"
                ),
            ]
        );
        // Strictly it's `undefined` alone, which a setter doesn't write.
        let ir = text::parse(&format!("ir 1;\n{ir}")).unwrap();
        let mut read = Source::default();
        read.read(source);
        let strict = check(&ir, &[], &read, true);
        let what = "a property read as `.A?` is written as `.A!`, not `.A`";
        assert!(
            strict.contains(&("P#set:e(A!)".into(), what.into())),
            "{strict:?}"
        );
    }

    #[test]
    fn the_source_declares_its_names() {
        let mut source = Source::default();
        let text = "/** The interface holds a class. */\n// type Not = string;\n\
                    interface A<T> extends B { set(key: string): void; get x(): T;\n  set x(v: T); }\n\
                    declare var C: { new(): A };\n\
                    declare namespace N { function f(): void; type D = string; }\n\
                    declare module \"m\" { export class E { set  y(v: string); } }";
        source.read(text);
        let mut names: Vec<&str> = source.names.iter().map(String::as_str).collect();
        names.sort();
        assert_eq!(names, ["A", "C", "D", "E", "N", "f"]);
        let mut accessors: Vec<_> = source.accessors.iter().collect();
        accessors.sort();
        let pair = |a: &str, b: &str| (a.to_string(), b.to_string());
        assert_eq!(accessors, [&pair("A", "x"), &pair("E", "y")]);
    }
}
