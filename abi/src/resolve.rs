//! What a type path names (IR.md §3, §4, §5).
//!
//! Paths are written relative to where they appear (IR.md §4). Inside a
//! namespace, `X` looks through the enclosing namespaces outwards; inside a
//! `module` block, the block's own declarations come before the globals. A
//! path based at a module specifier (`"node:buffer".Buffer`) names a
//! declaration of that block from anywhere, and a rooted one (`.X`) a
//! global.
//!
//! A path resolves in the scope of the IR that writes it (IR.md §5): its
//! own declarations, then those of each lib it is `with`, in order. So an
//! IR's declaration shadows a lib's for the IR's paths, and never for the
//! lib's own: [`Context::lib`] says which IR a path is written in.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};

use crate::ir::*;

/// A class, interface, enum or alias declaration.
#[derive(Clone, Copy, Debug)]
pub enum TypeDecl<'a> {
    Class(&'a Class),
    Enum(&'a Enum),
    Alias(&'a Alias),
}

/// A declaration's location: its module block, if any, and its full path
/// inside it.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Location {
    pub module: Option<String>,
    pub path: Vec<String>,
}

impl Location {
    /// Where the declaration's own types are written, for one of the
    /// IR's own: [`Symbols::inside`] is where a lib's are too.
    pub fn context(&self) -> Context<'_> {
        Context {
            module: self.module.as_deref(),
            namespace: self.path[..self.path.len() - 1]
                .iter()
                .map(String::as_str)
                .collect(),
            ..Context::default()
        }
    }

    /// The path naming the declaration from anywhere in the IR:
    /// [`Symbols::absolute_path`] names a lib's that the IR declares too.
    pub fn absolute(&self) -> Path {
        Path {
            base: match &self.module {
                Some(m) => Base::Module(m.clone()),
                None => Base::Root,
            },
            segments: self.path.clone(),
        }
    }
}

#[derive(Clone, Debug)]
pub enum Target<'a> {
    /// A type parameter in scope; the path is its name.
    TypeParam,
    /// An associated type of the enclosing class (§13); see
    /// [`Context::assoc`].
    Assoc,
    Decl(&'a Location, TypeDecl<'a>),
    /// The built-in `err` enum, when no user declaration shadows it.
    Err,
}

/// Where a path appears.
#[derive(Clone, Debug, Default)]
pub struct Context<'a> {
    pub module: Option<&'a str>,
    /// The enclosing namespaces, inside `module`.
    pub namespace: Vec<&'a str>,
    /// Type parameters in scope, innermost last.
    pub tparams: Vec<&'a str>,
    /// The enclosing class's associated types.
    pub assoc: Vec<&'a Assoc>,
    /// The type parameters in scope that [`Context::with_tparams`] added,
    /// for their bounds.
    pub bounds: Vec<&'a TypeParam>,
    /// The lib whose text the path is in, by its place among the libs the
    /// IR resolves against: a lib's member, or the inside of a lib's
    /// declaration ([`Symbols::inside`]). `None` in the IR itself.
    pub lib: Option<usize>,
}

impl<'a> Context<'a> {
    pub fn with_tparams(&self, ps: &'a [TypeParam]) -> Context<'a> {
        let mut cx = self.clone();
        cx.tparams.extend(ps.iter().map(|p| p.name.as_str()));
        cx.bounds.extend(ps);
        cx
    }

    /// Inside `c`: its type parameters and associated types in scope.
    pub fn with_class(&self, c: &'a Class) -> Context<'a> {
        let mut cx = self.with_tparams(&c.tparams);
        cx.assoc = c.assoc.iter().collect();
        cx
    }

    /// The associated type `path` names, if it names one.
    pub fn assoc(&self, path: &Path) -> Option<&'a Assoc> {
        match path.segments.as_slice() {
            [name] if path.base == Base::Lexical && !self.tparams.contains(&name.as_str()) => {
                self.assoc.iter().copied().find(|a| a.name == *name)
            }
            _ => None,
        }
    }
}

pub struct Symbols<'a> {
    /// The IR, then each lib.
    units: Vec<Unit<'a>>,
    /// The locations more than one of them declares.
    shared: HashSet<Location>,
    modules: HashSet<&'a str>,
    /// Whether the recursion of each alias asked about
    /// [grows](Symbols::grows), by the alias's path from anywhere.
    grows: RefCell<HashMap<Path, bool>>,
}

/// One IR's declarations.
struct Unit<'a> {
    /// Its `lib` name: none for an IR that isn't a lib.
    name: Option<&'a str>,
    types: HashMap<Location, (Location, TypeDecl<'a>)>,
    /// The `@js(name)`, if it has one, of each declaration, namespaces
    /// included.
    renames: HashMap<Location, Option<&'a str>>,
    /// The units its paths resolve in, in order: itself first (§5).
    scope: Vec<usize>,
}

/// The libs `ir`'s `with` names, in order, from those `supplied`; the
/// names no supplied lib declares, as `Err`.
pub fn libs_for<'a>(ir: &Ir, supplied: &'a [Ir]) -> Result<Vec<&'a Ir>, Vec<String>> {
    let mut libs = Vec::new();
    let mut missing = Vec::new();
    for name in &ir.with {
        match supplied.iter().find(|l| l.lib.as_ref() == Some(name)) {
            Some(l) => libs.push(l),
            None => missing.push(name.clone()),
        }
    }
    if missing.is_empty() {
        Ok(libs)
    } else {
        Err(missing)
    }
}

/// A declaration, with the lib that declares it: `None` for the IR itself.
type Found<'s, 'a> = (Option<usize>, &'s (Location, TypeDecl<'a>));

/// What `path` names of `cx`'s own: a type parameter or an associated type
/// in scope.
fn scoped<'s>(path: &Path, cx: &Context<'_>) -> Option<Target<'s>> {
    if path.base != Base::Lexical {
        return None;
    }
    let segs = &path.segments;
    if segs.len() == 1 && cx.tparams.contains(&segs[0].as_str()) {
        return Some(Target::TypeParam);
    }
    cx.assoc(path).map(|_| Target::Assoc)
}

impl<'a> Symbols<'a> {
    pub fn new(ir: &'a Ir) -> Symbols<'a> {
        Symbols::with_libs(ir, &[])
    }

    /// `ir`'s declarations, then those of the libs it resolves against
    /// (`with`, §5), which its own shadow for its own paths. A lib's paths
    /// resolve against the lib's declarations, then those of the libs its
    /// own `with` names.
    pub fn with_libs(ir: &'a Ir, libs: &[&'a Ir]) -> Symbols<'a> {
        let mut s = Symbols {
            units: Vec::new(),
            shared: HashSet::new(),
            modules: HashSet::new(),
            grows: RefCell::new(HashMap::new()),
        };
        s.unit(ir, (0..=libs.len()).collect());
        for (i, lib) in libs.iter().enumerate() {
            let named = |name: &String| libs.iter().position(|l| l.lib.as_ref() == Some(name));
            let with = lib.with.iter().filter_map(named).filter(|w| *w != i);
            s.unit(lib, [i].into_iter().chain(with).map(|l| l + 1).collect());
        }
        for (i, unit) in s.units.iter().enumerate() {
            let later =
                |loc: &&Location| s.units[i + 1..].iter().any(|u| u.types.contains_key(loc));
            let shared: Vec<Location> = unit.types.keys().filter(later).cloned().collect();
            s.shared.extend(shared);
        }
        s
    }

    fn unit(&mut self, ir: &'a Ir, scope: Vec<usize>) {
        self.units.push(Unit {
            name: ir.lib.as_deref(),
            types: HashMap::new(),
            renames: HashMap::new(),
            scope,
        });
        self.collect(None, &mut Vec::new(), &ir.items);
    }

    /// The units a path written in `lib` resolves in, in order.
    fn scope(&self, lib: Option<usize>) -> impl Iterator<Item = (Option<usize>, &Unit<'a>)> {
        let home = &self.units[lib.map_or(0, |l| l + 1)];
        home.scope
            .iter()
            .map(|u| (u.checked_sub(1), &self.units[*u]))
    }

    /// The lib that declares what `path` names in `cx`: `None` for the IR
    /// itself, and for a path that names no declaration.
    pub fn lib_of(&self, path: &Path, cx: &Context<'_>) -> Option<usize> {
        self.decl(path, cx).and_then(|(lib, _)| lib)
    }

    /// The name of a lib, by its place among the libs the IR resolves
    /// against ([`Symbols::lib_of`]).
    pub fn lib_name(&self, lib: usize) -> Option<&'a str> {
        self.units.get(lib + 1).and_then(|u| u.name)
    }

    /// Where the types inside the declaration `path` names in `cx` are
    /// written: its module and namespaces, in the IR that declares it. A
    /// lib's declaration reads in the lib's scope (§5).
    pub fn inside(&self, path: &Path, cx: &Context<'_>) -> Option<Context<'_>> {
        let (lib, (loc, _)) = self.decl(path, cx)?;
        Some(Context {
            lib,
            ..loc.context()
        })
    }

    /// The path that names, from any context, the declaration `path` names
    /// in `cx`; `path` itself when it names none. A lib's declaration that
    /// isn't the only one at its location is pinned to its lib.
    pub fn absolute_path(&self, path: &Path, cx: &Context<'_>) -> Path {
        match self.decl(path, cx) {
            Some((lib, (loc, _))) => self.pinned(loc, lib),
            None => path.clone(),
        }
    }

    fn pinned(&self, loc: &Location, lib: Option<usize>) -> Path {
        match lib {
            Some(lib) if self.shared.contains(loc) => Path {
                base: Base::Lib(lib, loc.module.clone()),
                segments: loc.path.clone(),
            },
            _ => loc.absolute(),
        }
    }

    /// The declarations a path in `from` can name, each with the lib that
    /// declares it: each location's first in `from`'s scope.
    fn visible<'s>(
        &'s self,
        from: &Context<'_>,
    ) -> impl Iterator<Item = (Option<usize>, &'s (Location, TypeDecl<'a>))> {
        let lib = from.lib;
        let units = self.scope(lib).enumerate();
        units.flat_map(move |(at, (declares, unit))| {
            let shadowed = move |loc: &Location| {
                let mut before = self.scope(lib).take(at);
                before.any(|(_, u)| u.types.contains_key(loc))
            };
            let seen = unit.types.values().filter(move |(loc, _)| !shadowed(loc));
            seen.map(move |d| (declares, d))
        })
    }

    fn collect(&mut self, module: Option<&'a str>, ns: &mut Vec<String>, items: &'a [Decl]) {
        let unit = self.units.len() - 1;
        for d in items {
            let rename = d.meta().attrs.js.rename();
            let decl = match d {
                Decl::Namespace(n) => {
                    ns.push(n.name.clone());
                    let loc = Location {
                        module: module.map(Into::into),
                        path: ns.clone(),
                    };
                    // A namespace declared in parts is renamed by any.
                    let js = self.units[unit].renames.entry(loc).or_default();
                    *js = js.or(rename);
                    self.collect(module, ns, &n.items);
                    ns.pop();
                    continue;
                }
                Decl::Module(m) => {
                    self.modules.insert(&m.spec);
                    self.collect(Some(&m.spec), &mut Vec::new(), &m.items);
                    continue;
                }
                Decl::Member(_) => continue,
                Decl::Class(c) => (&c.name, TypeDecl::Class(c)),
                Decl::Enum(e) => (&e.name, TypeDecl::Enum(e)),
                Decl::Alias(a) => (&a.name, TypeDecl::Alias(a)),
            };
            let mut path = ns.clone();
            path.push(decl.0.clone());
            let loc = Location {
                module: module.map(Into::into),
                path,
            };
            let js = self.units[unit].renames.entry(loc.clone()).or_default();
            *js = js.or(rename);
            self.units[unit]
                .types
                .entry(loc.clone())
                .or_insert((loc, decl.1));
        }
    }

    /// A declaration path in JS names (§4): each segment's `@js(name)`,
    /// or else its IR name.
    pub fn js_path(&self, module: Option<&str>, path: &[String]) -> Vec<String> {
        self.js_path_in(module, path, None)
    }

    /// [`Symbols::js_path`] of a declaration of `lib`'s
    /// ([`Symbols::lib_of`]).
    pub fn js_path_in(
        &self,
        module: Option<&str>,
        path: &[String],
        lib: Option<usize>,
    ) -> Vec<String> {
        (1..=path.len())
            .map(|n| {
                let loc = Location {
                    module: module.map(Into::into),
                    path: path[..n].to_vec(),
                };
                // The first to declare a type names it; a namespace is
                // every IR's that declares a part of it.
                let js = self
                    .scope(lib)
                    .find_map(|(_, u)| match u.renames.get(&loc)? {
                        None if !u.types.contains_key(&loc) => None,
                        js => Some(*js),
                    });
                match js.flatten() {
                    Some(js) => js.to_string(),
                    None => path[n - 1].clone(),
                }
            })
            .collect()
    }

    pub fn is_module(&self, spec: &str) -> bool {
        self.modules.contains(spec)
    }

    /// The declaration at `module` and `path` that a path written in
    /// `lib` names, with the lib that declares it.
    fn get(
        &self,
        module: Option<&str>,
        path: &[String],
        lib: Option<usize>,
    ) -> Option<Found<'_, 'a>> {
        let loc = Location {
            module: module.map(Into::into),
            path: path.to_vec(),
        };
        self.scope(lib)
            .find_map(|(declares, u)| Some((declares, u.types.get(&loc)?)))
    }

    /// [`Symbols::resolve`] to a declaration, which outlives the symbols.
    pub fn resolve_decl(&self, path: &Path, cx: &Context<'_>) -> Option<(Location, TypeDecl<'a>)> {
        self.decl(path, cx).map(|(_, (l, d))| (l.clone(), *d))
    }

    /// The declaration `path` names in `cx`, with the lib that declares
    /// it: none for a type parameter or an associated type in scope.
    fn decl(&self, path: &Path, cx: &Context<'_>) -> Option<Found<'_, 'a>> {
        match scoped(path, cx) {
            Some(_) => None,
            None => self.find(path, cx),
        }
    }

    fn find(&self, path: &Path, cx: &Context<'_>) -> Option<Found<'_, 'a>> {
        let segs = &path.segments;
        match &path.base {
            Base::Root => return self.get(None, segs, cx.lib),
            Base::Module(spec) => return self.get(Some(spec), segs, cx.lib),
            Base::Lib(lib, module) => {
                let loc = Location {
                    module: module.clone(),
                    path: segs.clone(),
                };
                return Some((Some(*lib), self.units.get(lib + 1)?.types.get(&loc)?));
            }
            Base::Lexical => {}
        }
        let scopes: Vec<Option<&str>> = match cx.module {
            Some(m) => vec![Some(m), None],
            None => vec![None],
        };
        for scope in scopes {
            let depth = if scope == cx.module {
                cx.namespace.len()
            } else {
                0
            };
            for k in (0..=depth).rev() {
                let mut full: Vec<String> =
                    cx.namespace[..k].iter().map(|s| s.to_string()).collect();
                full.extend(segs.iter().cloned());
                if let Some(found) = self.get(scope, &full, cx.lib) {
                    return Some(found);
                }
            }
        }
        None
    }

    /// `None` when the path names nothing declared. A path written in a
    /// lib ([`Context::lib`]) names the lib's own declarations first, and
    /// none of the IR's (§5).
    pub fn resolve(&self, path: &Path, cx: &Context<'_>) -> Option<Target<'_>> {
        if let Some(target) = scoped(path, cx) {
            return Some(target);
        }
        if let Some((_, (loc, decl))) = self.find(path, cx) {
            return Some(Target::Decl(loc, *decl));
        }
        path.is_err().then_some(Target::Err)
    }

    /// The alias `r` names, unfolded once: its type with every path made
    /// absolute and `r`'s arguments, else the defaults, for its
    /// parameters, so it reads in `cx` as `r` does. References inside it,
    /// to the alias itself too, stay as written. It comes with the
    /// alias's [`Symbols::absolute_path`], which tells it from every
    /// other.
    pub fn unfold(&self, r: &TypeRef, cx: &Context<'_>) -> Option<(Path, Type)> {
        let Some(Target::Decl(_, TypeDecl::Alias(a))) = self.resolve(&r.path, cx) else {
            return None;
        };
        let acx = self.inside(&r.path, cx)?.with_tparams(&a.tparams);
        let subst = self.args(r, a, &acx);
        let alias = self.absolute_path(&r.path, cx);
        Some((alias, self.absolute(&a.ty, &acx, &subst)))
    }

    /// What `r` gives each parameter of the alias `a` it names, whose
    /// type is written in `acx`: its argument, as written, else the
    /// default, else `Any`.
    fn args<'s>(&self, r: &TypeRef, a: &'s Alias, acx: &Context<'_>) -> HashMap<&'s str, Type> {
        let mut subst = HashMap::new();
        for (i, p) in a.tparams.iter().enumerate() {
            let t = match (r.args.get(i), &p.default) {
                (Some(t), _) => t.clone(),
                (None, Some(d)) => self.absolute(d, acx, &subst),
                (None, None) => Type::Any,
            };
            subst.insert(p.name.as_str(), t);
        }
        subst
    }

    /// `t` with its head unfolded until it isn't an alias.
    pub fn head(&self, t: &Type, cx: &Context<'_>) -> Type {
        self.head_via(t, cx).0
    }

    /// [`Symbols::head`], with each alias unfolded on the way.
    fn head_via(&self, t: &Type, cx: &Context<'_>) -> (Type, Vec<Path>) {
        let (mut t, mut via) = (t.clone(), Vec::new());
        // A valid IR's aliases reach a type constructor (§3).
        for _ in 0..64 {
            match &t {
                Type::Named(r) => match self.unfold(r, cx) {
                    Some((alias, u)) => {
                        via.push(alias);
                        t = u;
                    }
                    None => break,
                },
                _ => break,
            }
        }
        (t, via)
    }

    /// `t` without its empties, and whether it has a `?` and a `!` (§9),
    /// read from the outside in through its aliases: `M!` over
    /// `type M = Foo?` is `Foo?!`, and a `!` under a `?` is gone. A union
    /// has its arms' too (§8), and is then its arms as [`Symbols::union`]
    /// reads them; an alias of one that has none stays as written.
    pub fn empties(&self, t: &Type, cx: &Context<'_>) -> (Type, bool, bool) {
        let (t, undefined, null, _) = self.bare(t, cx, &mut Vec::new());
        (t, undefined, null)
    }

    /// [`Symbols::empties`], with the arms a union reads as. `on` are the
    /// union aliases being read: one of them is a back edge, and no union.
    fn bare(
        &self,
        t: &Type,
        cx: &Context<'_>,
        on: &mut Vec<Path>,
    ) -> (Type, bool, bool, Option<Vec<Type>>) {
        let (mut t, mut undefined, mut null) = (t.clone(), false, false);
        let mut arms = None;
        // A valid IR's aliases reach a type constructor (§3).
        for _ in 0..64 {
            match t {
                Type::Nullable(inner, n) => {
                    null |= n && !undefined;
                    undefined |= !n;
                    t = *inner;
                }
                Type::Named(_) | Type::Union(_) => match self.head_via(&t, cx) {
                    (h @ Type::Nullable(..), _) => t = h,
                    (Type::Union(written), via) if !via.iter().any(|a| on.contains(a)) => {
                        let depth = on.len();
                        on.extend(via);
                        let (read, u, n) = self.arms(&written, cx, on);
                        on.truncate(depth);
                        // The arms' empties are under the union's own.
                        null |= n && !undefined;
                        undefined |= u;
                        if u || n || matches!(t, Type::Union(_)) {
                            t = Type::Union(read.clone());
                        }
                        arms = Some(read);
                        break;
                    }
                    _ => break,
                },
                _ => break,
            }
        }
        // An alias that reaches itself through its empty isn't valid.
        while let Type::Nullable(inner, _) = t {
            t = *inner;
        }
        (t, undefined, null, arms)
    }

    /// The arms of a union as they read, and the `?` and `!` they bring it
    /// (§8): an arm's empties are the union's, a union that
    /// [`crate::union::splices`] is its literals in its place, and a
    /// literal is listed once, where it's first.
    pub fn union(&self, arms: &[Type], cx: &Context<'_>) -> (Vec<Type>, bool, bool) {
        self.arms(arms, cx, &mut Vec::new())
    }

    fn arms(&self, arms: &[Type], cx: &Context<'_>, on: &mut Vec<Path>) -> (Vec<Type>, bool, bool) {
        let mut out: Vec<Type> = Vec::new();
        let (mut undefined, mut null, mut both) = (false, false, false);
        for a in arms {
            let (t, u, n, inner) = self.bare(a, cx, on);
            undefined |= u;
            null |= n;
            both |= u && n;
            let listed = match inner {
                Some(inner) if crate::union::splices(&inner) => inner,
                _ => vec![t],
            };
            for t in listed {
                if !(matches!(t, Type::Lit(_)) && out.contains(&t)) {
                    out.push(t);
                }
            }
        }
        // `?!` if an arm has it, else `?`, else `!`.
        (out, undefined, both || null && !undefined)
    }

    /// `t`, written in `cx`, with every declaration's path absolute and
    /// the type parameters `subst` maps replaced.
    pub fn absolute(&self, t: &Type, cx: &Context<'_>, subst: &HashMap<&str, Type>) -> Type {
        let q = |t: &Type| self.absolute(t, cx, subst);
        let qb = |t: &Type| Box::new(q(t));
        let qs = |ts: &[Type]| ts.iter().map(q).collect::<Vec<_>>();
        let path = |p: &Path| self.absolute_path(p, cx);
        match t {
            Type::Vec(e) => Type::Vec(qb(e)),
            Type::VecBox(e) => Type::VecBox(qb(e)),
            Type::Array(e) => Type::Array(qb(e)),
            Type::ArrBox(e) => Type::ArrBox(qb(e)),
            Type::Tuple(ts) => Type::Tuple(qs(ts)),
            Type::TupleBox(ts) => Type::TupleBox(qs(ts)),
            Type::Future(v, e) => Type::Future(qb(v), path(e)),
            Type::Fn(f) => Type::Fn(Box::new(FnType {
                params: qs(&f.params),
                rest: f.rest,
                result: q(&f.result),
                throws: f.throws.as_ref().map(path),
            })),
            Type::View { mutable, elem } => Type::View {
                mutable: *mutable,
                elem: qb(elem),
            },
            Type::Nullable(t, null) => Type::optional(q(t), *null),
            Type::Index(m, k) => Type::Index(qb(m), qb(k)),
            Type::Union(ts) => Type::Union(qs(ts)),
            Type::Named(r) => match (self.resolve(&r.path, cx), &r.path.segments[..]) {
                (Some(Target::TypeParam), [name]) if subst.contains_key(name.as_str()) => {
                    subst[name.as_str()].clone()
                }
                _ => Type::Named(TypeRef {
                    path: path(&r.path),
                    args: qs(&r.args),
                }),
            },
            t => t.clone(),
        }
    }

    /// The declared enum whose arms each carry one of `ts`, and between
    /// them all of it: the union an erasing reading gives `M[K]` (§13).
    pub fn enum_of(&self, ts: &[Type], cx: &Context<'_>) -> Option<Type> {
        let none = HashMap::new();
        let want: Vec<Type> = ts.iter().map(|t| self.absolute(t, cx, &none)).collect();
        let mut found: Vec<(&Location, Option<usize>)> = self
            .visible(cx)
            .filter_map(|(lib, (loc, d))| {
                let TypeDecl::Enum(e) = d else { return None };
                let ecx = Context {
                    lib,
                    ..loc.context()
                };
                let fits = e.arms.len() == want.len()
                    && e.extends.is_empty()
                    && e.arms.iter().all(|a| match &a.payload[..] {
                        [t] => want.contains(&self.absolute(t, &ecx, &none)),
                        _ => false,
                    });
                fits.then_some((loc, lib))
            })
            .collect();
        found.sort_by_key(|(l, _)| (&l.module, &l.path));
        let (loc, lib) = found.first()?;
        Some(Type::Named(TypeRef {
            path: self.pinned(loc, *lib),
            args: Vec::new(),
        }))
    }

    /// Whether the alias at `loc` reaches itself, through other aliases.
    pub fn recursive(&self, loc: &Location) -> bool {
        self.site(&loc.absolute())
            .is_some_and(|(to, ..)| self.reached(&to).contains(&to))
    }

    /// Whether the recursion of the alias at `loc` grows (§3).
    pub fn grows(&self, loc: &Location) -> bool {
        self.site(&loc.absolute())
            .is_some_and(|(alias, ..)| self.grows_at(&alias))
    }

    /// The erased reading of `r` (§13), where it names an alias whose
    /// recursion grows: each of the alias's type parameters `Any`. `None`
    /// for any other reference, and for one written so.
    pub fn grown(&self, r: &TypeRef, cx: &Context<'_>) -> Option<TypeRef> {
        let (lib, (loc, TypeDecl::Alias(a))) = self.decl(&r.path, cx)? else {
            return None;
        };
        let args = vec![Type::Any; a.tparams.len()];
        (r.args != args && self.grows_at(&self.pinned(loc, lib))).then(|| TypeRef {
            path: r.path.clone(),
            args,
        })
    }

    /// The alias `path` names from anywhere, with that path as
    /// [`Symbols::absolute_path`] gives it and where its type is written.
    fn site(&self, path: &Path) -> Option<(Path, &'a Alias, Context<'_>)> {
        let (lib, (loc, TypeDecl::Alias(a))) = self.find(path, &Context::default())? else {
            return None;
        };
        let inside = Context {
            lib,
            ..loc.context()
        };
        Some((self.pinned(loc, lib), a, inside.with_tparams(&a.tparams)))
    }

    /// The aliases the type of the alias at `path` names, and those
    /// theirs name.
    fn reached(&self, path: &Path) -> HashSet<Path> {
        let mut seen = HashSet::new();
        if let Some((_, a, cx)) = self.site(path) {
            self.reach(&a.ty, &cx, &mut seen);
        }
        seen
    }

    fn reach(&self, t: &Type, cx: &Context<'_>, seen: &mut HashSet<Path>) {
        t.walk(&mut |t| {
            let Type::Named(r) = t else { return };
            if let Some(Target::Decl(_, TypeDecl::Alias(b))) = self.resolve(&r.path, cx) {
                if seen.insert(self.absolute_path(&r.path, cx)) {
                    let inside = self.inside(&r.path, cx).unwrap_or_default();
                    self.reach(&b.ty, &inside.with_tparams(&b.tparams), seen);
                }
            }
        });
    }

    /// Whether the recursion of the alias at `path` grows (§3): among its
    /// references, a chain of feeds comes back to a parameter, one of
    /// them nested.
    fn grows_at(&self, path: &Path) -> bool {
        if let Some(grows) = self.grows.borrow().get(path) {
            return *grows;
        }
        // The aliases of the recursion: those it reaches that reach it.
        let own = self.reached(path);
        let back = |b: &&Path| *b == path || self.reached(b).contains(path);
        let rec = own.iter().filter(|_| own.contains(path)).filter(back);
        let rec: Vec<_> = rec.filter_map(|b| self.site(b)).collect();
        let on: Vec<Path> = rec.iter().map(|(p, ..)| p.clone()).collect();
        // A parameter, as its alias and its place, feeds another, nested
        // or not.
        type Param = (usize, usize);
        let mut feeds: Vec<(Param, Param, bool)> = Vec::new();
        for (i, (_, a, cx)) in rec.iter().enumerate() {
            let param = |t: &Type| match t {
                Type::Named(n) if matches!(self.resolve(&n.path, cx), Some(Target::TypeParam)) => {
                    a.tparams.iter().position(|p| p.name == n.path.segments[0])
                }
                _ => None,
            };
            a.ty.walk(&mut |t| {
                let Type::Named(r) = t else { return };
                let to = self.absolute_path(&r.path, cx);
                let Some(j) = on.iter().position(|p| *p == to) else {
                    return;
                };
                let (_, b, bcx) = &rec[j];
                let args = self.args(r, b, bcx);
                for (q, p) in b.tparams.iter().enumerate() {
                    let arg = self.expanded(&args[p.name.as_str()], cx, &on);
                    let mut whole = &arg;
                    while let Type::Nullable(t, _) = whole {
                        whole = t;
                    }
                    arg.walk(&mut |t| {
                        if let Some(from) = param(t) {
                            feeds.push(((i, from), (j, q), !std::ptr::eq(t, whole)));
                        }
                    });
                }
            });
        }
        let returns = |from: Param, to: Param| {
            let mut fed = vec![from];
            let mut at = 0;
            while at < fed.len() {
                let next = feeds.iter().filter(|f| f.0 == fed[at]).map(|f| f.1);
                for p in next.collect::<Vec<_>>() {
                    if !fed.contains(&p) {
                        fed.push(p);
                    }
                }
                at += 1;
            }
            fed.contains(&to)
        };
        let grows = feeds
            .iter()
            .any(|(p, q, nested)| *nested && returns(*q, *p));
        let mut known = self.grows.borrow_mut();
        known.extend(on.into_iter().map(|p| (p, grows)));
        known.insert(path.clone(), grows);
        grows
    }

    /// `t` with each alias it names, but those `on`, as its type.
    fn expanded(&self, t: &Type, cx: &Context<'_>, on: &[Path]) -> Type {
        t.map_named(&|r| {
            let (alias, u) = self.unfold(r, cx)?;
            if on.contains(&alias) {
                return None;
            }
            let on: Vec<Path> = on.iter().cloned().chain([alias]).collect();
            Some(self.expanded(&u, cx, &on))
        })
    }
}
