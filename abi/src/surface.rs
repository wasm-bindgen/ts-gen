//! The surface of a generation target (IR.md §17): the declarations of an
//! IR that a set of roots holds.
//!
//! A root holds what it names whole. A held declaration holds, as a type,
//! each declaration of the IR its types name, and so on. A declaration of
//! a `with` lib is referenced, never held: reach stops there.
//!
//! * A function, getter, setter or constant of the top level or of a
//!   namespace is held only by a root: no type names a value.
//! * A class, interface or enum held as a type is without what binds
//!   through its own JS value ([`Held::keeps`]), and nothing is reached
//!   through what it is without.
//! * A namespace held as a type is the path to what it holds, and no more.
//! * A class an `@js` expression or `@js(new = ...)` names is used as a
//!   value there, and is held whole.
//! * A `module` block is what its export list names (§5). A local of the
//!   block is held as any declaration a type names is, and
//!   [`Surface::exported_as`] is each name the module exports a
//!   declaration under.

use std::collections::{BTreeSet, HashMap, HashSet};

use crate::ir::*;
use crate::protocol;
use crate::resolve::{Context, Location, Symbols, TypeDecl};
use crate::union::BUFFER_HANDLES;

/// What a generation target is made of.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Root {
    /// Everything the IR itself holds: its globals and every `module`
    /// block, whole, a block's locals with it.
    Ir,
    /// The globals alone: the top-level declarations outside every
    /// `module` block, the language module's exports among them, and each
    /// type of a block whose constructor runs a global (`@js(new = ...)`,
    /// §6).
    Global,
    /// What the export lists of the `module` blocks of that specifier name
    /// (§5): each type, value and namespace the module exports. A local of
    /// the block is held only as a type one of them names. With them, each
    /// type declared elsewhere whose constructor runs one of the module's
    /// values.
    Module(String),
    /// The declarations at a path of JS names, as an export list names
    /// them (§5): a type, the functions, getter and setter of that name,
    /// and a namespace with everything in it. A lexical path is read in
    /// the globals and in every `module` block, a rooted one in the
    /// globals, a module-based one in that block. In a block the first
    /// segment is a name its export list gives, which names what the
    /// entries of that name do, or else a local's own. The path of a JS
    /// value a constructor runs (`@js(new = ...)`, §6), or of a namespace
    /// of such values, names that constructor's type.
    Decl(Path),
}

impl Root {
    /// The root `spec` names in `ir`: [`protocol::GLOBAL`] the globals, the
    /// specifier of a `module` block that block, else a declaration path
    /// (`Request`, `TailStream.TailEvent`, `"node:fs".Stats`).
    pub fn named(spec: &str, ir: &Ir) -> Root {
        let is_module = |d: &Decl| matches!(d, Decl::Module(m) if m.spec == spec);
        if spec == protocol::GLOBAL {
            Root::Global
        } else if ir.items.iter().any(is_module) {
            Root::Module(spec.into())
        } else {
            match crate::text::parse_type(spec) {
                Ok(Type::Named(r)) if r.args.is_empty() => Root::Decl(r.path),
                _ => Root::Decl(Path::new(spec.split('.'))),
            }
        }
    }
}

/// How much of a declaration a surface holds.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Held {
    /// What a value of the type is: see [`Held::keeps`]. A namespace is
    /// only the path to what it holds.
    Type,
    /// The declaration as declared.
    Whole,
}

impl Held {
    /// Whether the member `m` of a class, interface or enum is held with
    /// it. A type is without its statics and its constructors, which bind
    /// through the declaration's JS value or the one `@js(new = ...)`
    /// names; an `@js(object ...)` constructor needs no value, and stays.
    /// A constant is a static as any other: no value of the type has it.
    pub fn keeps(self, m: &Member) -> bool {
        let value = m.is_static
            || matches!(m.kind, MemberKind::New(_)) && m.meta.attrs.js.object().is_none();
        self == Held::Whole || !value
    }
}

/// The declarations a set of roots holds, by [`Location`]: a value's is
/// its container's path and its IR name, which its overloads share.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Surface {
    types: HashMap<Location, Held>,
    values: HashSet<Location>,
    namespaces: HashMap<Location, Held>,
    exported: HashMap<Location, Vec<String>>,
    missing: Vec<Root>,
}

impl Surface {
    /// How the class, interface, enum, alias or struct at `loc` is held.
    pub fn ty(&self, loc: &Location) -> Option<Held> {
        self.types.get(loc).copied()
    }

    /// Whether the functions, getter and setter at `loc`, or the constant,
    /// are held.
    pub fn value(&self, loc: &Location) -> bool {
        self.values.contains(loc)
    }

    /// How the namespace at `loc` is held.
    pub fn namespace(&self, loc: &Location) -> Option<Held> {
        self.namespaces.get(loc).copied()
    }

    /// The types held, in order of location.
    pub fn types(&self) -> Vec<(&Location, Held)> {
        sorted(self.types.iter().map(|(l, h)| (l, *h)))
    }

    /// The values held, in order of location.
    pub fn values(&self) -> Vec<&Location> {
        let values = sorted(self.values.iter().map(|l| (l, Held::Whole)));
        values.into_iter().map(|(l, _)| l).collect()
    }

    /// The namespaces held, in order of location.
    pub fn namespaces(&self) -> Vec<(&Location, Held)> {
        sorted(self.namespaces.iter().map(|(l, h)| (l, *h)))
    }

    /// The specifiers of the `module` blocks with a held declaration.
    pub fn modules(&self) -> BTreeSet<&str> {
        let locs = self.types.keys().chain(&self.values);
        let locs = locs.chain(self.namespaces.keys());
        locs.filter_map(|l| l.module.as_deref()).collect()
    }

    /// The names the export list of its `module` block gives the type,
    /// value or namespace at `loc`, in the list's order (§5): none for a
    /// local, for a declaration inside a namespace, which its namespace's
    /// names export, and outside a block.
    pub fn exported_as(&self, loc: &Location) -> &[String] {
        self.exported.get(loc).map_or(&[], Vec::as_slice)
    }

    /// The roots that name nothing in the IR.
    pub fn missing(&self) -> &[Root] {
        &self.missing
    }
}

fn sorted<'s>(held: impl Iterator<Item = (&'s Location, Held)>) -> Vec<(&'s Location, Held)> {
    let mut held: Vec<_> = held.collect();
    held.sort_by_key(|(l, _)| (&l.module, &l.path));
    held
}

/// The surface of `roots` in `ir`, which resolves against `libs` (`with`,
/// §5).
pub fn surface(ir: &Ir, libs: &[&Ir], roots: &[Root]) -> Surface {
    let sym = Symbols::with_libs(ir, libs);
    let mut reach = Reach {
        sym: &sym,
        out: Surface::default(),
        queue: Vec::new(),
    };
    let blocks = || {
        ir.items.iter().filter_map(|d| match d {
            Decl::Module(m) => Some(m),
            _ => None,
        })
    };
    for m in blocks() {
        for d in &m.items {
            let loc = Location {
                module: Some(m.spec.clone()),
                path: d.name().into_iter().map(Into::into).collect(),
            };
            for name in m.exported_as(d) {
                let names = reach.out.exported.entry(loc.clone()).or_default();
                if !names.iter().any(|n| n == name) {
                    names.push(name.into());
                }
            }
        }
    }
    for root in roots {
        let globals = |d: &&Decl| !matches!(d, Decl::Module(_));
        let blocks = blocks();
        // Every JS value of a place.
        let values = |base| Path {
            base,
            segments: Vec::new(),
        };
        let found = match root {
            Root::Ir => {
                ir.items.iter().for_each(|d| reach.whole(d, None, &[]));
                true
            }
            Root::Global => {
                let items = ir.items.iter().filter(globals);
                items.for_each(|d| reach.whole(d, None, &[]));
                reach.constructed(&ir.items, None, &[], &values(Base::Root));
                true
            }
            Root::Module(spec) => {
                let mut found = false;
                for m in blocks.filter(|m| m.spec == *spec) {
                    let exported = |d: &&Decl| m.exported_as(d).next().is_some();
                    let items = m.items.iter().filter(exported);
                    items.for_each(|d| reach.whole(d, Some(&m.spec), &[]));
                    found = true;
                }
                let module = Base::Module(spec.clone());
                reach.constructed(&ir.items, None, &[], &values(module));
                found
            }
            Root::Decl(path) => {
                let mut found = reach.constructed(&ir.items, None, &[], path);
                let segs = &path.segments;
                if matches!(path.base, Base::Lexical | Base::Root) {
                    found |= reach.select(&ir.items, &[], None, &[], segs);
                }
                for m in blocks {
                    let named = match &path.base {
                        Base::Lexical => true,
                        Base::Module(spec) => *spec == m.spec,
                        Base::Root | Base::Lib(..) => false,
                    };
                    if named {
                        let exports = m.exports.as_deref().unwrap_or_default();
                        found |= reach.select(&m.items, exports, Some(&m.spec), &[], segs);
                    }
                }
                found
            }
        };
        if !found {
            reach.out.missing.push(root.clone());
        }
        reach.close();
    }
    reach.out
}

struct Reach<'s, 'a> {
    sym: &'s Symbols<'a>,
    out: Surface,
    /// The types whose hold grew, each with the hold it had: what the
    /// growth adds is still to be followed.
    queue: Vec<(Location, TypeDecl<'a>, Option<Held>)>,
}

impl<'a> Reach<'_, 'a> {
    /// Holds `d`, declared in `module` and the namespaces `ns`, whole.
    fn whole(&mut self, d: &'a Decl, module: Option<&'a str>, ns: &[&'a str]) {
        let at = |name: &str| Location {
            module: module.map(Into::into),
            path: ns.iter().copied().chain([name]).map(Into::into).collect(),
        };
        match d {
            Decl::Module(m) => self.whole_items(&m.items, Some(&m.spec), &[]),
            Decl::Namespace(n) => {
                let loc = at(&n.name);
                self.contain(&loc);
                self.out.namespaces.insert(loc, Held::Whole);
                let inner = [ns, &[n.name.as_str()]].concat();
                self.whole_items(&n.items, module, &inner);
            }
            Decl::Class(c) => self.hold(at(&c.name), TypeDecl::Class(c), Held::Whole),
            Decl::Enum(e) => self.hold(at(&e.name), TypeDecl::Enum(e), Held::Whole),
            Decl::Alias(a) => self.hold(at(&a.name), TypeDecl::Alias(a), Held::Whole),
            Decl::Struct(s) => self.hold(at(&s.name), TypeDecl::Struct(s), Held::Whole),
            Decl::Member(m) => {
                let Some(name) = m.kind.name() else { return };
                let loc = at(name);
                self.contain(&loc);
                self.out.values.insert(loc);
                let cx = Context {
                    module,
                    namespace: ns.to_vec(),
                    ..Context::default()
                };
                self.member(m, &cx);
            }
        }
    }

    fn whole_items(&mut self, items: &'a [Decl], module: Option<&'a str>, ns: &[&'a str]) {
        items.iter().for_each(|d| self.whole(d, module, ns));
    }

    /// Holds whole the declarations of `items` at `segs`, a path of JS
    /// names, with `exports` the list of their block. A first segment the
    /// list gives names what its entries of that name do. Returns whether
    /// there is one.
    fn select(
        &mut self,
        items: &'a [Decl],
        exports: &'a [ExportName],
        module: Option<&'a str>,
        ns: &[&'a str],
        segs: &[String],
    ) -> bool {
        let Some((head, rest)) = segs.split_first() else {
            return false;
        };
        let entries: Vec<&ExportName> = exports.iter().filter(|e| e.public() == head).collect();
        let mut found = false;
        for d in items {
            let named = match d {
                _ if !entries.is_empty() => entries.iter().any(|e| e.names(d)),
                Decl::Module(_) => false,
                Decl::Member(m) => {
                    let name = m.meta.attrs.js.rename().or(m.kind.name());
                    name == Some(head.as_str())
                }
                d => {
                    // A namespace declared in parts is renamed by any.
                    let path: Vec<String> =
                        ns.iter().copied().chain(d.name()).map(Into::into).collect();
                    let js = self.sym.js_path(module, &path);
                    js.last() == Some(head)
                }
            };
            match d {
                _ if !named => {}
                _ if rest.is_empty() => {
                    self.whole(d, module, ns);
                    found = true;
                }
                Decl::Namespace(n) => {
                    let inner = [ns, &[n.name.as_str()]].concat();
                    found |= self.select(&n.items, &[], module, &inner, rest);
                }
                _ => {}
            }
        }
        found
    }

    /// Holds whole each class of `items` with a constructor that runs the
    /// JS value at `path`, or one inside it. Returns whether there is one.
    fn constructed(
        &mut self,
        items: &'a [Decl],
        module: Option<&'a str>,
        ns: &[&'a str],
        path: &Path,
    ) -> bool {
        let runs = |value: &Path| {
            let place = match &value.base {
                Base::Lexical => module,
                Base::Module(spec) | Base::Lib(_, Some(spec)) => Some(spec.as_str()),
                Base::Root | Base::Lib(_, None) => None,
            };
            let placed = match &path.base {
                Base::Lexical => true,
                Base::Root => place.is_none(),
                Base::Module(spec) => place == Some(spec),
                Base::Lib(..) => false,
            };
            placed && value.segments.starts_with(&path.segments)
        };
        let mut found = false;
        for d in items {
            match d {
                Decl::Module(m) => found |= self.constructed(&m.items, Some(&m.spec), &[], path),
                Decl::Namespace(n) => {
                    let inner = [ns, &[n.name.as_str()]].concat();
                    found |= self.constructed(&n.items, module, &inner, path);
                }
                Decl::Class(c) => {
                    let mut values = c.members.iter().filter_map(|m| m.meta.attrs.js.new_value());
                    if values.any(runs) {
                        self.whole(d, module, ns);
                        found = true;
                    }
                }
                _ => {}
            }
        }
        found
    }

    /// Holds the type at `loc` as `held`, if it isn't held as much yet.
    fn hold(&mut self, loc: Location, decl: TypeDecl<'a>, held: Held) {
        let before = self.out.ty(&loc);
        if before >= Some(held) {
            return;
        }
        self.contain(&loc);
        self.out.types.insert(loc.clone(), held);
        self.queue.push((loc, decl, before));
    }

    /// Holds the namespaces around `loc` as the path to it.
    fn contain(&mut self, loc: &Location) {
        for n in 1..loc.path.len() {
            let ns = Location {
                module: loc.module.clone(),
                path: loc.path[..n].to_vec(),
            };
            self.out.namespaces.entry(ns).or_insert(Held::Type);
        }
    }

    /// Follows what each type held names, until nothing is added.
    fn close(&mut self) {
        while let Some((loc, decl, before)) = self.queue.pop() {
            let Some(held) = self.out.ty(&loc) else {
                continue;
            };
            let cx = loc.context();
            // What it held before is followed already.
            let added = |m: &&Member| held.keeps(m) && !before.is_some_and(|b| b.keeps(m));
            match decl {
                TypeDecl::Class(c) => {
                    let cx = cx.with_class(c);
                    if before.is_none() {
                        self.tparams(&c.tparams, &cx);
                        for parent in c.extends.iter().chain(&c.implements) {
                            self.ty(&Type::Named(parent.clone()), &cx);
                        }
                        for (element, t) in c.assoc.iter().flat_map(|a| &a.rows) {
                            self.ty(element, &cx);
                            self.ty(t, &cx);
                        }
                    }
                    for m in c.members.iter().filter(added) {
                        self.member(m, &cx);
                    }
                }
                TypeDecl::Enum(e) => {
                    if before.is_none() {
                        for base in &e.extends {
                            self.name(base, &cx, Held::Type);
                        }
                        for arm in &e.arms {
                            arm.payload.iter().for_each(|t| self.ty(t, &cx));
                            let preds = arm.meta.attrs.js.instance().unwrap_or_default();
                            for of in preds.iter().filter_map(|p| p.of.as_ref()) {
                                self.name(of, &cx, Held::Type);
                            }
                        }
                    }
                    for m in e.members.iter().filter(added) {
                        self.member(m, &cx);
                    }
                }
                TypeDecl::Alias(a) if before.is_none() => {
                    let cx = cx.with_tparams(&a.tparams);
                    self.tparams(&a.tparams, &cx);
                    self.ty(&a.ty, &cx);
                }
                TypeDecl::Alias(_) => {}
                TypeDecl::Struct(s) if before.is_none() => {
                    s.fields.iter().for_each(|f| self.ty(&f.ty, &cx));
                }
                TypeDecl::Struct(_) => {}
            }
        }
    }

    fn tparams(&mut self, ps: &[TypeParam], cx: &Context<'_>) {
        for p in ps {
            match &p.bound {
                Some(Bound::Subtype(t) | Bound::KeyOf(t)) => self.ty(t, cx),
                Some(Bound::In(ts)) => ts.iter().for_each(|t| self.ty(t, cx)),
                None => {}
            }
            if let Some(d) = &p.default {
                self.ty(d, cx);
            }
        }
    }

    /// Follows the signature and the `@js` expressions of `m`, in `cx`.
    fn member(&mut self, m: &Member, cx: &Context<'_>) {
        let cx = cx.with_tparams(&m.tparams);
        self.tparams(&m.tparams, &cx);
        for p in &m.params {
            self.ty(&p.ty, &cx);
        }
        self.ty(&m.result, &cx);
        if let Some(e) = &m.throws {
            self.name(e, &cx, Held::Type);
        }
        let js = &m.meta.attrs.js;
        let lets = js.iter().filter_map(|j| match j {
            JsEntry::Let(x, _) => Some(x.as_str()),
            _ => None,
        });
        let params = m.params.iter().map(|p| p.name.as_str());
        let bound: Vec<&str> = params.chain(lets).chain(["$result"]).collect();
        for j in js {
            match j {
                JsEntry::Object(e) | JsEntry::Let(_, e) | JsEntry::Cancel(e) => {
                    self.expr(e, &bound, &cx)
                }
                JsEntry::Args(es) | JsEntry::Super(es) => {
                    es.iter().for_each(|e| self.expr(e, &bound, &cx))
                }
                // A JS value path: a class where the IR declares it one.
                JsEntry::New(p) => self.value([p.clone()].into_iter(), &cx),
                _ => {}
            }
        }
    }

    /// Holds whole the class each path of `e` starts at, but one through a
    /// parameter, a `let` or `$result` (§7).
    fn expr(&mut self, e: &Expr, bound: &[&str], cx: &Context<'_>) {
        match e {
            Expr::Ref { path, call } => {
                if !bound.contains(&path[0].as_str()) {
                    // The longest prefix naming a class, as validation reads it.
                    let prefixes = (1..=path.len()).rev();
                    self.value(prefixes.map(|n| Path::new(path[..n].iter().cloned())), cx);
                }
                for a in call.iter().flatten() {
                    self.expr(a, bound, cx);
                }
            }
            Expr::Array(es) => es.iter().for_each(|e| self.expr(e, bound, cx)),
            Expr::Fill { fields, .. } => fields.iter().for_each(|(_, e)| self.expr(e, bound, cx)),
            Expr::Lit(_) | Expr::Undefined | Expr::Spread(_) => {}
        }
    }

    /// Holds whole the class the first of `paths` to name one names.
    fn value(&mut self, mut paths: impl Iterator<Item = Path>, cx: &Context<'_>) {
        let class =
            |p: &Path| matches!(self.sym.resolve_decl(p, cx), Some((_, TypeDecl::Class(_))));
        if let Some(p) = paths.find(class) {
            self.name(&p, cx, Held::Whole);
        }
    }

    /// Holds as a type what `t`, written in `cx`, names: a union's arms
    /// among them (§8). An erasing reading of `M[K]` is the type it states
    /// (§13), and `M` held as a type names its properties'.
    fn ty(&mut self, t: &Type, cx: &Context<'_>) {
        let (mut paths, mut buffer) = (Vec::new(), false);
        t.walk(&mut |t| match t {
            Type::Named(r) => paths.push(r.path.clone()),
            Type::Future(_, e) => paths.push(e.clone()),
            Type::Fn(f) => paths.extend(f.throws.clone()),
            Type::Buffer => buffer = true,
            _ => {}
        });
        // A `buffer` is also passed as each class it's one of (§7).
        if buffer {
            paths.extend(BUFFER_HANDLES.map(|n| Path::rooted([n])));
        }
        for p in paths {
            self.name(&p, cx, Held::Type);
        }
    }

    /// Holds as `held` the declaration `path` names in `cx`, unless a lib
    /// declares it.
    fn name(&mut self, path: &Path, cx: &Context<'_>, held: Held) {
        if self.sym.lib_of(path, cx).is_some() {
            return;
        }
        if let Some((loc, decl)) = self.sym.resolve_decl(path, cx) {
            self.hold(loc, decl, held);
        }
    }
}
