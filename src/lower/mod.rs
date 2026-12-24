//! Lowering: the parsed `.d.ts` to the ts-gen IR (`IR.md`).
//!
//! The parse is the front end: it resolves names, merges declarations and
//! evaluates type-level constructs. Lowering makes the TypeScript-level
//! decisions the IR leaves out: unions in parameters expand into overloads,
//! constants move into `@js(args = (...))`, and `null`/`undefined` become
//! `T?`, `T!` or `T?!`. The result
//! is one canonical IR per input, independent of any language generator.

mod assoc;
mod callables;
mod kinds;
mod names;
mod order;
mod pad;
mod refine;
mod tops;
mod types;
mod unnamed;
mod walk;

use std::collections::{HashMap, HashSet};

use indexmap::{IndexMap, IndexSet};
use ts_gen_abi::ir as abi;
use ts_gen_abi::resolve::{Context, Location, Symbols, TypeDecl};

use crate::context::{GlobalContext, TypeId};
use crate::ir::{
    AbiTag, EnumSource, FunctionDecl, InterfaceDecl, Member, Module, ModuleContext, NamespaceDecl,
    TypeKind, TypeRef, VariableDecl,
};
use crate::parse::docs::Stated;
use crate::parse::scope::ScopeId;
use crate::provides::Provides;

/// A lowered IR, with what lowering couldn't express faithfully.
pub struct Lowered {
    pub ir: abi::Ir,
    pub diagnostics: Vec<String>,
    /// The declarations left out of the IR, which a generator has nothing
    /// to bind.
    pub unlowered: Vec<Unlowered>,
    /// The `@tw-abi` tags on numeric literals that are no constants:
    /// errors, as a tag there states the scalar of a constant alone.
    pub stray_tags: Vec<StrayTag>,
    /// The constants declared again with another value, which is left
    /// out: errors, as TypeScript has a redeclaration of another type be.
    pub redeclared: Vec<String>,
}

/// A `@tw-abi` tag on a numeric literal that lowered to no constant.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StrayTag {
    pub message: String,
    /// Whether `--annotate` or `--attr` laid the tag over the input, where
    /// it fails the run.
    pub overlaid: bool,
}

/// A constant of the scalar its tag states, by where it is declared.
struct StatedConstant {
    place: Place,
    /// The class or `enum` it is a static of: its name in the IR, and
    /// its JS name.
    class: Option<(String, String)>,
    name: String,
    value: f64,
    tag: AbiTag,
}

impl StatedConstant {
    fn owner(&self) -> Location {
        let class = self.class.as_ref().map(|(decl, _)| decl.as_str());
        self.place.owner(class)
    }
}

/// A declaration left out of the IR.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Unlowered {
    /// The class or interface declaring it, where the IR places it, or
    /// the module and namespaces declaring a function or variable.
    pub owner: Location,
    /// Its JS name there: a member's, `constructor`, or the function's or
    /// variable's own, which a construct signature takes too. An index
    /// signature has none.
    pub name: Option<String>,
    /// Its warning, among [`Lowered::diagnostics`].
    pub message: String,
}

/// Producer configuration: what the `.d.ts` can't say.
pub struct Options {
    /// Callback parameters called at most once, as `Owner.member.param`
    /// or `function.param` in JS names: they're `@once` (IR.md §14).
    pub once: Vec<String>,
    /// Make a future-returning call cancellable when it takes a dictionary
    /// with an `AbortSignal` `signal` (IR.md §16).
    pub cancel: bool,
    /// What the module provides to JS (`--provides`), as exports (§17).
    pub provides: Provides,
    /// Concrete bounds, as `Decl.Param` and IR types (`Map.K` → `Str`,
    /// `f64`), for generics a language concretizes (§13).
    pub bounds: Vec<(String, Vec<abi::Type>)>,
    /// Produce a lib IR (§5) instead.
    pub lib: Option<LibOptions>,
    /// Lib IRs that declare the lib types the input references, instead
    /// of stubs (`with`, §5).
    pub with: Vec<abi::Ir>,
    /// `T | null | undefined` keeps three states as `T?!`. Otherwise it's
    /// `T?`, writing `undefined`, which TS accepts there (§9).
    pub strict_nullable: bool,
    /// Keep `K extends keyof M` and `M[K]` as written (§13). Otherwise
    /// they lower as an erasing reading has them: the key a string, the
    /// index the union of the map's values.
    pub keyed: bool,
    /// Declarations a value is one of, by their IR paths (`Name`,
    /// `NS.Name`, `"spec".Name`), whatever names them (§4): none is a
    /// `type interface`.
    pub roots: Vec<String>,
    /// State an interface the declarations name only as a map a `type
    /// interface` (§4). Otherwise the input states none, as if each were
    /// a root, but what extends a lib's `type interface`.
    pub type_interfaces: bool,
}

/// A lib IR to produce: `lib <name>;` with the root declarations, at
/// their global names. The rest of the input reads as lib types, as if it
/// weren't declared, and a root's defaulted type parameters take their
/// defaults, so a reference names only the ones it must.
#[derive(Clone, Debug, Default)]
pub struct LibOptions {
    pub name: String,
    pub roots: Vec<String>,
}

impl Default for Options {
    fn default() -> Self {
        Options {
            once: Vec::new(),
            cancel: true,
            provides: Provides::default(),
            bounds: Vec::new(),
            lib: None,
            with: Vec::new(),
            strict_nullable: false,
            keyed: true,
            roots: Vec::new(),
            type_interfaces: true,
        }
    }
}

/// A `--bound` spec, `Decl.Param=T,U` (`Map.K=Str,f64`), with the types
/// in IR syntax.
pub fn parse_bound(spec: &str) -> Result<(String, Vec<abi::Type>), String> {
    let (target, types) = spec
        .split_once('=')
        .ok_or_else(|| format!("`{spec}`: expected `Decl.Param=Type,...`"))?;
    let src = format!("ir 1;\nf(x: ({types}));\n");
    let ir = ts_gen_abi::text::parse(&src).map_err(|e| format!("`{spec}`: {e}"))?;
    let types = match ir.items.first() {
        Some(abi::Decl::Member(m)) => match &m.params[0].ty {
            abi::Type::Tuple(ts) => ts.clone(),
            t => vec![t.clone()],
        },
        _ => unreachable!(),
    };
    Ok((target.trim().to_string(), types))
}

/// Lower every declaration of `module` to one IR.
pub fn lower(module: &Module, gctx: &GlobalContext) -> Lowered {
    lower_with(module, gctx, &Options::default())
}

/// [`lower`], configured.
pub fn lower_with(module: &Module, gctx: &GlobalContext, opts: &Options) -> Lowered {
    // A path is written before the aliases are declared, around each one
    // that would shadow its name. An alias left out shadows nothing after
    // all, so lowering starts over without it.
    let mut left_out = LeftOut::default();
    loop {
        let mut l = Lowerer::new(module, gctx, opts, &left_out);
        l.index();
        // A use written before its declaration reads these too.
        for &id in &module.types {
            let place = Place::of(&gctx.get_type(id).module_context);
            if l.in_lib(id, &place) {
                l.literal_params(id, &place);
            }
        }
        for &id in &module.types {
            let place = Place::of(&gctx.get_type(id).module_context);
            if !l.in_lib(id, &place) {
                continue;
            }
            l.decl(id, &place);
        }
        l.emit_pulled();
        l.provide();
        let shadowing = l.state_aliases();
        if shadowing.aliases.is_empty() && shadowing.renames.is_empty() {
            return l.finish();
        }
        left_out.aliases.extend(shadowing.aliases);
        left_out.renames.extend(shadowing.renames);
    }
}

/// An import's overload that another one derives is dropped: one that is
/// a variant (IR.md §7) of an overload with a parameter of an enum that has
/// a variant per arm, the same call with the same result (`new
/// RegExp(string)` beside `new RegExp(RegExp | string)`), and one whose
/// own variants are all another's. One that names a parameter otherwise
/// stays, and so does one whose parameter is an enum arm of the other's,
/// which derives its own arms' variants where the arm derives none. An
/// overload whose only variants are a `buffer`'s classes drops none.
fn settle_unions(ir: &mut abi::Ir, libs: &[abi::Ir]) {
    use ts_gen_abi::key::Keyed;
    use ts_gen_abi::union;
    let libs: Vec<&abi::Ir> = libs.iter().collect();
    let keys = ts_gen_abi::key::Keys::with_libs(ir, &libs);
    let all = keys.members();
    let module = |k: &Keyed<'_>| match &k.role {
        ts_gen_abi::key::Role::Import(m) => Some(m.clone()),
        ts_gen_abi::key::Role::Export => None,
    };
    let by_key: HashMap<(Option<String>, &str), &Keyed<'_>> = all
        .iter()
        .map(|k| ((module(k), k.key.as_str()), k))
        .collect();
    let same = |o: &abi::Member, m: &abi::Member| {
        let named = o
            .params
            .iter()
            .zip(&m.params)
            .all(|(a, b)| a.name == b.name);
        o.result == m.result
            && o.throws == m.throws
            && o.tparams == m.tparams
            && union::same_call(o, m)
            && named
    };
    // Where `o` takes an arm of `m`'s enum that derives variants of its
    // own.
    let derives = |o: &Keyed<'_>, m: &abi::Member| {
        let pairs = o.member.params.iter().zip(&m.params);
        pairs
            .filter(|(a, b)| a.ty != b.ty)
            .any(|(a, _)| union::expands(&keys, &a.ty, &o.cx))
    };
    let mut derived: HashSet<*const abi::Member> = HashSet::new();
    // Each member's variants' keys, by module.
    type Variants = HashSet<(Option<String>, String)>;
    let mut calls: Vec<(&Keyed<'_>, Variants)> = Vec::new();
    for k in &all {
        let m = k.member;
        let import = matches!(k.role, ts_gen_abi::key::Role::Import(_));
        if !import || !m.params.iter().any(|p| union::expands(&keys, &p.ty, &k.cx)) {
            continue;
        }
        let mut set = HashSet::new();
        for (key, _) in union::variants(&keys, k) {
            if let Some(&o) = by_key.get(&(module(k), key.as_str())) {
                if same(o.member, m) && !derives(o, m) {
                    derived.insert(o.member);
                }
            }
            set.insert((module(k), key));
        }
        calls.push((k, set));
    }
    // An overload whose every variant is another's is one of its variants
    // too: `new(value: F64OrStr)` beside `new(value: F64OrStrOrDate)`. One
    // past `MAX_VARIANTS` enumerates none, which is no subset.
    for (o, within) in calls.iter().filter(|(_, within)| !within.is_empty()) {
        let wider = |(m, set): &(&Keyed<'_>, HashSet<_>)| {
            !std::ptr::eq(m.member, o.member) && set.len() > within.len() && within.is_subset(set)
        };
        if calls.iter().any(|c| wider(c) && same(o.member, c.0.member)) {
            derived.insert(o.member);
        }
    }
    walk::retain_members(&mut ir.items, &mut |m| !derived.contains(&(m as *const _)));
}

/// Leaves out of each class a parent it states that the IR has as none of
/// a class's (IR.md §4), by the validator's rules
/// ([`ts_gen_abi::keyed::unfit`]): an interface with a member the class
/// has no declaration of, which the lowering gave it no copy of, as a
/// lib's interface's. An interface among `extends` is one it implements.
/// Each left out is warned of.
fn settle_heritage(ir: &mut abi::Ir, libs: &[abi::Ir]) -> Vec<String> {
    use ts_gen_abi::keyed::{unfit, Unfit};
    fn classes<'a>(
        items: &'a [abi::Decl],
        cx: &Context<'a>,
        each: &mut impl FnMut(&'a abi::Class, &Context<'a>),
    ) {
        for d in items {
            match d {
                abi::Decl::Namespace(n) => {
                    let mut inner = cx.clone();
                    inner.namespace.push(&n.name);
                    classes(&n.items, &inner, each);
                }
                abi::Decl::Module(m) => {
                    let inner = Context {
                        module: Some(&m.spec),
                        ..Context::default()
                    };
                    classes(&m.items, &inner, each);
                }
                abi::Decl::Class(c) => each(c, cx),
                abi::Decl::Enum(_) | abi::Decl::Member(_) | abi::Decl::Alias(_) => {}
            }
        }
    }
    let libs: Vec<&abi::Ir> = libs.iter().collect();
    let mut warnings = Vec::new();
    // A parent one class loses is one its subclasses had by it.
    for _ in 0..8 {
        let symbols = Symbols::with_libs(ir, &libs);
        let mut found = HashMap::new();
        classes(&ir.items, &Context::default(), &mut |c, cx| {
            if c.kind != abi::ClassKind::Class {
                return;
            }
            let unfit = unfit(&symbols, c, &cx.with_class(c));
            if !unfit.is_empty() {
                found.insert(c as *const abi::Class as usize, unfit);
            }
        });
        if found.is_empty() {
            break;
        }
        walk::classes(&mut ir.items, &mut |c| {
            let Some(mut unfit) = found.remove(&(c as *const abi::Class as usize)) else {
                return;
            };
            unfit.sort_by_key(|(implemented, i, _)| std::cmp::Reverse((*implemented, *i)));
            for (implemented, i, unfit) in unfit {
                let parents = if implemented {
                    &mut c.implements
                } else {
                    &mut c.extends
                };
                let parent = parents.remove(i);
                let (name, path) = (&c.name, ts_gen_abi::text::print_path(&parent.path));
                match unfit {
                    Unfit::Interface => {
                        if !c.implements.contains(&parent) {
                            c.implements.push(parent);
                        }
                    }
                    Unfit::Second => warnings.push(format!(
                        "`{name}` extends `{path}` after another class: a class has one prototype chain, so it is left out"
                    )),
                    Unfit::NoInterface => warnings.push(format!(
                        "`{name}` implements `{path}`, which the IR has as no interface, so it is left out"
                    )),
                    Unfit::Lacks(slot) => warnings.push(format!(
                        "`{name}` implements `{path}` and has no `{slot}`, which the input gives it no declaration of, so `{path}` is left out"
                    )),
                }
            }
        });
    }
    warnings
}

/// The declaration of `ir` that `spec` names: a path of IR names, or a
/// global by its JS name, as a generator's `--export` writes it.
fn root_named(ir: &abi::Ir, symbols: &Symbols<'_>, spec: &str) -> Option<Location> {
    let top = Context::default();
    let path = match ts_gen_abi::text::parse_type(spec) {
        Ok(abi::Type::Named(r)) if r.args.is_empty() => r.path,
        _ => abi::Path::new(spec.split('.')),
    };
    if symbols.lib_of(&path, &top).is_some() {
        return None;
    }
    if let Some((loc, _)) = symbols.resolve_decl(&path, &top) {
        return Some(loc);
    }
    let renamed = |d: &&abi::Decl| abi::JsEntries::rename(&d.meta().attrs.js[..]) == Some(spec);
    let name = ir.items.iter().find(renamed)?.name()?;
    let (loc, _) = symbols.resolve_decl(&abi::Path::rooted([name]), &top)?;
    Some(loc)
}

/// Whether `spec` names a class, interface, enum or alias of `ir`, as a
/// root does ([`Options::roots`]).
pub fn names_declaration(ir: &abi::Ir, libs: &[abi::Ir], spec: &str) -> bool {
    let libs: Vec<&abi::Ir> = libs.iter().collect();
    root_named(ir, &Symbols::with_libs(ir, &libs), spec).is_some()
}

/// States each interface of `maps` a `type interface` (IR.md §4): its
/// properties and its parents, and nothing that binds. Returns what one
/// that had more loses, to warn of.
fn state_maps(
    ir: &mut abi::Ir,
    maps: &HashSet<Location>,
    heirs: &HashSet<Location>,
) -> Vec<String> {
    use ts_gen_abi::reach;
    type Maps = HashSet<Location>;
    fn state(
        items: &mut [abi::Decl],
        at: &mut Location,
        (maps, heirs): (&Maps, &Maps),
        lost: &mut Vec<String>,
    ) {
        for d in items {
            match d {
                abi::Decl::Namespace(n) => {
                    at.path.push(n.name.clone());
                    state(&mut n.items, at, (maps, heirs), lost);
                    at.path.pop();
                }
                abi::Decl::Module(m) => {
                    let mut inner = Location {
                        module: Some(m.spec.clone()),
                        path: Vec::new(),
                    };
                    state(&mut m.items, &mut inner, (maps, heirs), lost);
                }
                abi::Decl::Class(c) => {
                    at.path.push(c.name.clone());
                    if maps.contains(at) {
                        // A dictionary's constructor, its setters and the
                        // writer of an open map build and write a value,
                        // which a map has none of.
                        // An heir of a lib's map is one whatever it
                        // declares, a dictionary too.
                        let heir = heirs.contains(at);
                        let written = |m: &&abi::Member| match &m.kind {
                            _ if m.is_static => true,
                            abi::MemberKind::Set(_) => heir,
                            abi::MemberKind::New(None) => {
                                heir || abi::JsEntries::object(&m.meta.attrs.js[..]).is_none()
                            }
                            _ => m.indexing().is_none() && !reach::is_property(m),
                        };
                        let mut names: Vec<String> = Vec::new();
                        for m in c.members.iter().filter(written) {
                            let name = match &m.kind {
                                abi::MemberKind::Set(_) => "setters".to_string(),
                                kind => format!("`{}`", kind.name().unwrap_or("new")),
                            };
                            if !names.contains(&name) {
                                names.push(name);
                            }
                        }
                        if let Some((last, rest)) = names.split_last() {
                            let name = at.path.join(".");
                            let names = match rest {
                                [] => last.clone(),
                                rest => format!("{} and {last}", rest.join(", ")),
                            };
                            lost.push(match heir {
                                true => format!(
                                    "`{name}`: nothing names it and it extends a lib's `type interface`, which no value is, so it is one without its {names}"
                                ),
                                false => format!(
                                    "`{name}`: nothing but a `keyof` or an index names it, so it is a `type interface` without its {names}; `--root {name}` keeps it whole"
                                ),
                            });
                        }
                        reach::as_map(c);
                    }
                    at.path.pop();
                }
                abi::Decl::Enum(_) | abi::Decl::Member(_) | abi::Decl::Alias(_) => {}
            }
        }
    }
    let mut lost = Vec::new();
    if !maps.is_empty() {
        let mut at = Location {
            module: None,
            path: Vec::new(),
        };
        state(&mut ir.items, &mut at, (maps, heirs), &mut lost);
    }
    lost
}

/// The interface classes of `items`, by location.
fn interfaces<'a>(
    items: &'a [abi::Decl],
    at: &mut Location,
    out: &mut HashMap<Location, &'a abi::Class>,
) {
    for d in items {
        match d {
            abi::Decl::Namespace(n) => {
                at.path.push(n.name.clone());
                interfaces(&n.items, at, out);
                at.path.pop();
            }
            abi::Decl::Module(m) => {
                let mut inner = Location {
                    module: Some(m.spec.clone()),
                    path: Vec::new(),
                };
                interfaces(&m.items, &mut inner, out);
            }
            abi::Decl::Class(c) if c.kind == abi::ClassKind::Interface => {
                at.path.push(c.name.clone());
                out.insert(at.clone(), c);
                at.path.pop();
            }
            _ => {}
        }
    }
}

fn addr(m: &abi::Member) -> usize {
    m as *const abi::Member as usize
}

/// Each setter and getter of one property of a class whose setter writes
/// what the getter reads however each spells its type (IR.md §6), as the
/// validator compares them: `get x(): Alias` beside `set x(v: Expanded)`.
/// By address, for [`callables::accessors_apart`].
fn one_fields(ir: &abi::Ir, libs: &[abi::Ir]) -> HashSet<(usize, usize)> {
    use ts_gen_abi::ir::JsEntries;
    let libs: Vec<&abi::Ir> = libs.iter().collect();
    let keys = ts_gen_abi::key::Keys::with_libs(ir, &libs);
    let name = |m: &abi::Member| {
        let js = m.meta.attrs.js.rename().or(m.kind.name());
        (js.map(str::to_owned), m.is_static)
    };
    let mut out = HashSet::new();
    for k in keys.members() {
        let s = k.member;
        let (Some(c), abi::MemberKind::Set(_), [p]) = (k.class(), &s.kind, s.params.as_slice())
        else {
            continue;
        };
        let getter = |g: &&abi::Member| matches!(g.kind, abi::MemberKind::Get(_));
        for g in c.members.iter().filter(getter) {
            if name(g) == name(s) && ts_gen_abi::validate::writes(&keys, &p.ty, &g.result, &k.cx) {
                out.insert((addr(s), addr(g)));
            }
        }
    }
    out
}

/// A warning for each member that reads a union with arms the bridge
/// can't tell apart (IR.md §8). A JS value becomes the union in an
/// import's result and an export's parameter, and the other way round
/// inside a function type: in the arguments of one JS calls, and the
/// result of one JS provides. With `lookups`, it is the unions a lookup
/// states that it reads as (IR.md §13) alone.
///
/// It reads the IR as it is written out, each enum with its arms in the
/// order they are tested in and under the tests they have
/// ([`order::arms`], [`refine::arms`]), so what it warns of is what a
/// read does. `written` is the union each enum of a use is named for
/// ([`kinds::name_unions`]), which is what the warning calls it.
fn indistinct_reads(
    ir: &abi::Ir,
    libs: &[abi::Ir],
    lookups: bool,
    written: &HashMap<Location, String>,
) -> Vec<String> {
    let libs: Vec<&abi::Ir> = libs.iter().collect();
    let keys = ts_gen_abi::key::Keys::with_libs(ir, &libs);
    let mut out = Vec::new();
    for k in keys.members() {
        let export = k.role == ts_gen_abi::key::Role::Export;
        let mut read = |t: &abi::Type, incoming: bool, what: &str| {
            let mut reads = Reads {
                symbols: &keys.symbols,
                seen: HashSet::new(),
                found: Vec::new(),
                lookups,
                stated: false,
                written,
            };
            reads.ty(t, &k.cx, incoming);
            for found in reads.found {
                out.push(format!("`{}`: {what} reads {found}", k.key));
            }
        };
        for p in &k.member.params {
            read(&p.ty, export, &format!("parameter `{}`", p.name));
        }
        read(&k.member.result, !export, "the result");
    }
    out
}

/// The unions one type's values are read into whose arms can't be told
/// apart.
struct Reads<'a> {
    symbols: &'a Symbols<'a>,
    /// The enums and aliases walked, each by direction; an alias with
    /// type parameters only while it's walked.
    seen: HashSet<(Location, bool)>,
    found: Vec<String>,
    /// Whether only what a lookup states is read, and whether `ty` is
    /// inside one.
    lookups: bool,
    stated: bool,
    /// The union an enum is named for, as it's written.
    written: &'a HashMap<Location, String>,
}

impl Reads<'_> {
    /// `incoming`: a value of `t` comes from JS.
    fn ty(&mut self, t: &abi::Type, cx: &Context<'_>, incoming: bool) {
        use abi::Type as T;
        match t {
            T::Nullable(t, _) | T::Array(t) | T::ArrBox(t) | T::Future(t, _) => {
                self.ty(t, cx, incoming)
            }
            T::Tuple(ts) | T::TupleBox(ts) => ts.iter().for_each(|t| self.ty(t, cx, incoming)),
            T::Fn(f) => {
                f.params.iter().for_each(|p| self.ty(p, cx, !incoming));
                self.ty(&f.result, cx, incoming);
            }
            T::Index(_, _, Some(top)) if self.lookups => {
                let outer = std::mem::replace(&mut self.stated, true);
                self.ty(top, cx, incoming);
                self.stated = outer;
            }
            // A lookup is an argument here: an alias has it where its
            // type does.
            T::Named(r) if self.lookups && !self.stated => {
                let alias = match self.symbols.resolve_decl(&r.path, cx) {
                    Some((loc, TypeDecl::Alias(_))) if !r.args.is_empty() => Some(loc),
                    _ => None,
                };
                let at = alias.map(|loc| (loc, incoming));
                let unfolded = match &at {
                    Some(at) if self.seen.insert(at.clone()) => self.symbols.unfold(r, cx),
                    _ => None,
                };
                match unfolded {
                    Some((_, u)) => self.ty(&u, cx, incoming),
                    None => r.args.iter().for_each(|t| self.ty(t, cx, incoming)),
                }
                if let Some(at) = at {
                    self.seen.remove(&at);
                }
            }
            T::Named(r) => {
                let Some((loc, decl)) = self.symbols.resolve_decl(&r.path, cx) else {
                    return;
                };
                let at = (loc, incoming);
                if matches!(decl, TypeDecl::Class(_)) || !self.seen.insert(at.clone()) {
                    return;
                }
                let own = self.symbols.lib_of(&r.path, cx).is_none();
                let this = match self.written.get(&at.0).filter(|_| own) {
                    Some(written) => written.clone(),
                    None => ts_gen_abi::text::print_type(t),
                };
                match self.symbols.unfold(r, cx) {
                    Some((_, u @ T::Union(_))) => self.union(&u, cx, incoming, this),
                    Some((_, u)) => self.ty(&u, cx, incoming),
                    None => self.union(t, cx, incoming, this),
                }
                // Its next use may read other arguments.
                if matches!(decl, TypeDecl::Alias(a) if !a.tparams.is_empty()) {
                    self.seen.remove(&at);
                }
            }
            T::Union(_) => self.union(t, cx, incoming, ts_gen_abi::text::print_type(t)),
            _ => {}
        }
    }

    /// `t` is a union, or names an enum, written as `this`.
    fn union(&mut self, t: &abi::Type, cx: &Context<'_>, incoming: bool, this: String) {
        use ts_gen_abi::{enums, union};
        let symbols = self.symbols;
        let read = union::with_flat(symbols, t, cx, |flat| {
            let mut found = Vec::new();
            if incoming && flat.shape == enums::Shape::Payload {
                for (test, arms) in union::indistinct(symbols, flat) {
                    let names: Vec<String> = arms
                        .iter()
                        .map(|&i| format!("`{}`", flat.arms[i].arm.name))
                        .collect();
                    let (last, rest) = names.split_last().unwrap();
                    found.push(format!(
                        "`{this}`, whose arms {} and {last} can't be told apart ({test}): each reads as {}",
                        rest.join(", "),
                        names[0]
                    ));
                }
                for (arm, by, alt) in union::shadowed(symbols, flat) {
                    found.push(format!(
                        "`{this}`, whose arm `{}` reads as `{}` where {}",
                        flat.arms[arm].arm.name,
                        flat.arms[by].arm.name,
                        ts_gen_abi::instance::describe(&alt)
                    ));
                }
            }
            // An arm's payload crosses with its union.
            let payloads: Vec<abi::Type> = match flat.shape {
                enums::Shape::Payload => union::payloads(symbols, flat),
                _ => Vec::new(),
            };
            (found, payloads)
        });
        let Some((found, payloads)) = read.flatten() else {
            return;
        };
        self.found.extend(found);
        for t in &payloads {
            self.ty(t, &Context::default(), incoming);
        }
    }
}

/// A `with` lib type's lib, arity and kind, an enum's and a union alias's
/// `None`.
type LibType = (String, usize, Option<abi::ClassKind>);

/// Each `with` lib type, by its dotted path through the lib's namespaces
/// (`Intl.DateTimeFormatOptions`).
fn lib_types(libs: &[abi::Ir]) -> HashMap<String, LibType> {
    fn walk(lib: &str, prefix: &str, items: &[abi::Decl], out: &mut HashMap<String, LibType>) {
        for d in items {
            let (ty, arity, kind) = match d {
                abi::Decl::Class(c) => (&c.name, c.tparams.len(), Some(c.kind)),
                abi::Decl::Enum(e) => (&e.name, 0, None),
                abi::Decl::Namespace(n) => {
                    walk(lib, &format!("{prefix}{}.", n.name), &n.items, out);
                    continue;
                }
                _ => continue,
            };
            out.entry(format!("{prefix}{ty}"))
                .or_insert((lib.to_string(), arity, kind));
        }
    }
    let mut out = HashMap::new();
    for lib in libs {
        if let Some(name) = &lib.lib {
            walk(name, "", &lib.items, &mut out);
        }
    }
    out
}

/// The leaves, their paths rooted, of each `with` lib enum
/// that its lib wrote out ([`types::pairs_beside_array`]), by its dotted
/// path. One nested as an arm gives its own where it is written out too.
fn lib_written(
    libs: &[abi::Ir],
    types: &HashMap<String, LibType>,
) -> HashMap<String, Vec<types::Leaf>> {
    use ts_gen_abi::union;
    use types::Leaf;
    fn leaves(symbols: &Symbols<'_>, t: &abi::Type, depth: usize) -> Option<Vec<Leaf>> {
        let cx = Context::default();
        let arms = union::with_flat(symbols, t, &cx, |flat| {
            // An arm is a leaf of the alias as written when it is one
            // value or a string literal.
            let arm = |a: &ts_gen_abi::enums::FlatArm<'_>| match (
                a.arm.payload.as_slice(),
                &a.arm.meta.attrs.js[..],
            ) {
                _ if a.is_fallback() => None,
                ([], [abi::JsEntry::Literal(l)]) => match l {
                    abi::Literal::Str(s) => Some(Leaf::Str(s.clone())),
                    abi::Literal::Int(n) => Some(Leaf::Num(*n as f64)),
                    abi::Literal::Float(n) => Some(Leaf::Num(n.0)),
                    abi::Literal::Bool(b) => Some(Leaf::Bool(*b)),
                    abi::Literal::Null => None,
                },
                ([t], _) => Some(Leaf::Ty(symbols.absolute(t, &a.context(), &HashMap::new()))),
                _ => None,
            };
            flat.arms.iter().map(arm).collect::<Option<Vec<Leaf>>>()
        });
        let mut out = Vec::new();
        for leaf in arms??? {
            let nested = match &leaf {
                Leaf::Ty(t @ (abi::Type::Named(_) | abi::Type::Union(_))) if depth < 8 => {
                    leaves(symbols, t, depth + 1)
                }
                _ => None,
            };
            match nested {
                Some(ls) => out.extend(ls),
                None => out.push(leaf),
            }
        }
        let values: Vec<abi::Type> = out
            .iter()
            .filter_map(|l| match l {
                Leaf::Ty(t) => Some(t.clone()),
                _ => None,
            })
            .collect();
        let mut rooted = true;
        for t in &values {
            t.walk(&mut |t| {
                rooted &= !matches!(t, abi::Type::Named(r) if r.path.base != abi::Base::Root)
            });
        }
        (rooted && types::pairs_beside_array(&values)).then_some(out)
    }
    let libs: Vec<&abi::Ir> = libs.iter().collect();
    let Some((first, rest)) = libs.split_first() else {
        return HashMap::new();
    };
    let symbols = Symbols::with_libs(first, rest);
    let mut out = HashMap::new();
    for (name, (_, arity, kind)) in types {
        if kind.is_some() || *arity > 0 {
            continue;
        }
        let t = abi::Type::Named(abi::TypeRef {
            path: abi::Path::rooted(name.split('.')),
            args: Vec::new(),
        });
        if let Some(leaves) = leaves(&symbols, &t, 0) {
            out.insert(name.clone(), leaves);
        }
    }
    out
}

/// Where a declaration lives in the IR: its `module` block, if any, and the
/// namespaces inside it.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub(crate) struct Place {
    pub module: Option<String>,
    pub ns: Vec<String>,
}

impl Place {
    /// Where the IR has the declaration `name` of this place.
    pub(crate) fn location(&self, name: &str) -> Location {
        let ns = self.ns.iter().map(|s| names::escape_type(s));
        Location {
            module: self.module.clone(),
            path: ns.chain([name.to_string()]).collect(),
        }
    }

    fn of(cx: &ModuleContext) -> Place {
        Place {
            module: cx.specifier().map(Into::into),
            ns: Vec::new(),
        }
    }

    pub(crate) fn child(&self, name: &str) -> Place {
        let mut p = self.clone();
        p.ns.push(name.into());
        p
    }

    /// The value `name` declared here, by its path as written.
    pub(crate) fn written(&self, name: &str) -> String {
        let path: Vec<&str> = self.ns.iter().map(String::as_str).chain([name]).collect();
        path.join(".")
    }

    /// Where the IR declares its values, or the statics of `class` in it.
    fn owner(&self, class: Option<&str>) -> Location {
        let ns = self.ns.iter().map(|n| names::escape_type(n));
        Location {
            module: self.module.clone(),
            path: ns.chain(class.map(String::from)).collect(),
        }
    }
}

/// The union an alias of string literals is: of two or more, where a lone
/// literal's alias stays the enum of it.
fn literal_alias(e: &crate::ir::StringEnumDecl) -> Option<abi::Type> {
    let set = types::literals(e);
    let lit = |s: &String| abi::Type::Lit(abi::Literal::Str(s.clone()));
    (e.source == EnumSource::Alias && set.len() > 1)
        .then(|| abi::Type::Union(set.iter().map(lit).collect()))
}

/// A type a file read as a script, or a namespace, exports under another
/// name than its block has it by (`export { Writable as WritableStream }`).
/// Neither has an export list to name it, so the name is an alias of the
/// type, declared where it's exported (IR.md §3).
pub(crate) struct Rename {
    pub place: Place,
    /// The name it's exported under.
    pub public: String,
    /// The name its block has it by, which reads as `target` in `scope`.
    pub local: String,
    pub scope: ScopeId,
    pub target: TypeId,
}

impl Rename {
    /// The full path of its alias.
    pub(crate) fn key(&self) -> (Option<String>, Vec<String>) {
        let mut path = self.place.ns.clone();
        path.push(names::escape_type(&self.public));
        (self.place.module.clone(), path)
    }
}

/// The aliases an earlier lowering left out after writing paths around
/// them, each with its warning: one the input writes by its id, and a
/// [`Rename`]'s by its full path.
#[derive(Default)]
pub(crate) struct LeftOut {
    pub aliases: HashMap<TypeId, String>,
    pub renames: HashMap<(Option<String>, Vec<String>), String>,
}

/// A type declaration's IR identity.
#[derive(Clone, Debug)]
pub(crate) struct DeclInfo {
    pub place: Place,
    /// The IR name: the JS name, escaped when it's reserved.
    pub name: String,
}

#[derive(Default)]
struct Container {
    entries: Vec<Entry>,
    namespaces: IndexMap<String, Container>,
    /// What a use declares here, emitted after the declarations: an alias,
    /// an error enum.
    synth: Vec<abi::Decl>,
    /// What the docs of a namespace's blocks state of it.
    stated: Option<Stated>,
}

enum Entry {
    Decl(Box<abi::Decl>),
    Namespace(String),
}

impl Container {
    fn at(&mut self, ns: &[String]) -> &mut Container {
        match ns.split_first() {
            None => self,
            Some((first, rest)) => {
                if !self.namespaces.contains_key(first) {
                    self.entries.push(Entry::Namespace(first.clone()));
                }
                self.namespaces.entry(first.clone()).or_default().at(rest)
            }
        }
    }
}

pub(crate) struct Lowerer<'a> {
    module: &'a Module,
    gctx: &'a GlobalContext,
    opts: &'a Options,
    /// What the module exports (§17), after the imports.
    exported: Vec<abi::Decl>,
    info: HashMap<TypeId, DeclInfo>,
    /// The full path of every type declaration, by module block.
    declared: HashSet<(Option<String>, Vec<String>)>,
    /// Where each alias is declared.
    alias_places: HashMap<TypeId, Place>,
    /// The aliases a use names, each with its IR name: a function type, or
    /// a union.
    kept: HashMap<TypeId, String>,
    /// The full paths of those that are function types.
    fn_aliases: HashSet<(Option<String>, Vec<String>)>,
    /// The union each union alias read declares, at its place with its
    /// parameters open: `None` where the IR has no such declaration.
    unions: HashMap<TypeId, Option<abi::Type>>,
    /// The union of each declared alias of one, by full path.
    union_aliases: HashMap<(Option<String>, Vec<String>), abi::Type>,
    /// The input's aliases, in order, each declared once every use is
    /// lowered (IR.md §3).
    aliases: Vec<TypeId>,
    /// Their full paths, which a path to another declaration mustn't
    /// resolve to.
    aliased: HashSet<(Option<String>, Vec<String>)>,
    left_out: &'a LeftOut,
    /// The types exported under another name with no export list to say
    /// so, each declared as an alias after the input's own.
    renames: Vec<Rename>,
    /// Set while an alias's own type is lowered for its declaration.
    stating: Option<Stating>,
    /// The values that are the class a type alias of their name states
    /// ([`Self::is_alias_class`]), each left out once the alias is
    /// declared.
    class_values: Vec<(TypeId, Place)>,
    /// The name a namespace exports each class or nested namespace under,
    /// where it isn't its own: its JS name.
    exported_names: HashMap<TypeId, String>,
    /// The full path of every class, for namespace folding.
    classes: HashSet<(Option<String>, Vec<String>)>,
    /// The full path of every interface with an `instance` (IR.md §4),
    /// which the bridge tells from another object as it does a class.
    tested: HashSet<(Option<String>, Vec<String>)>,
    /// Whether each interface has an `instance` ([`Self::is_tested`]),
    /// `None` while it's being decided.
    decided: std::cell::RefCell<HashMap<TypeId, Option<bool>>>,
    /// Every type name used anywhere, so synthesized names stay unique
    /// across the output, by their words.
    taken: ts_gen_abi::naming::Used,
    globals: Container,
    modules: IndexMap<String, Container>,
    /// Lib types the input references but doesn't declare.
    stubs: IndexMap<String, (abi::ClassKind, usize)>,
    /// The values each module exports, by its specifier, as
    /// [`Self::exports`] names them.
    reached: std::cell::RefCell<HashMap<String, HashSet<String>>>,
    /// The stubs of names nothing declares, a lib type's or not.
    nowhere: indexmap::IndexSet<String>,
    /// The warnings of a constructor that requires nothing, each with
    /// where its interface is.
    requires_nothing: Vec<(Location, String)>,
    /// The `Record` interfaces referenced, by name.
    records: indexmap::IndexSet<&'static str>,
    /// The key parameters of the signature being lowered as written.
    keyed: Vec<String>,
    /// Each `with` lib type, by its dotted path.
    lib_types: HashMap<String, LibType>,
    /// The global interfaces of the input that add to a declaration it
    /// is read beside ([`Self::merges`]), each with the built-in of the
    /// model its name is, which a reference to it resolves to as it does
    /// with no such block written. They declare nothing.
    merged: HashMap<TypeId, Option<TypeId>>,
    /// Each `with` lib union an import writes out, by its dotted path,
    /// with the leaves it is written as.
    lib_written: HashMap<String, Vec<types::Leaf>>,
    /// The `with` libs referenced.
    with_used: HashSet<String>,
    /// The enums lowering declares, by what each is of: an error enum's
    /// classes, a lone literal.
    synth: HashMap<String, (Place, String)>,
    /// The full path of every enum a type names: a TypeScript `enum`, and
    /// a lone literal's.
    enums: HashSet<(Option<String>, Vec<String>)>,
    /// The enums lowering declares, by full path. With the stubs and the
    /// `Record` interfaces they are the declarations it makes up, which
    /// stay only where the IR names them.
    made_up: HashSet<(Option<String>, Vec<String>)>,
    /// In lib mode, the enums and sets of literals outside the roots that
    /// the output references, by full path, emitted at their own place
    /// after the roots.
    pulled: indexmap::IndexSet<(Option<String>, Vec<String>)>,
    /// The literals of every declared set of string literals, an `enum` or
    /// an alias, by full path.
    literals: HashMap<(Option<String>, Vec<String>), Vec<String>>,
    /// The `--bound` keys a type parameter took.
    bounds_used: HashSet<String>,
    /// The type parameters in scope where a copy is written that aren't
    /// where it is read (IR.md §4): a declaration of such a name is
    /// named from the root, past the parameter.
    hides: Vec<String>,
    pending_assoc: HashMap<TypeId, Vec<assoc::Pending>>,
    /// Each associated type's name, by its declaration and TS spelling.
    assoc_names: HashMap<(TypeId, String), String>,
    assocs: assoc::Assocs,
    /// The enums each literal-only type parameter is instantiated at, by
    /// declaration and parameter index: its `in` bound.
    lit_args: HashMap<(Place, String, usize), Vec<abi::Type>>,
    /// A literal-only parameter passed on to another declaration's
    /// (`extends RoundingOptions<Units>`), whose bound then takes in its.
    passed: Vec<(LitParam, LitParam)>,
    /// Namespace functions and values folded into a same-named class's
    /// statics (IR.md §4).
    folded: HashMap<(Place, String), Vec<callables::Overload>>,
    /// The instance properties of a class that are its members whatever
    /// its statics declare: those of the interfaces it implements (IR.md
    /// §4), and every one of a class no export reaches, whose statics
    /// have no JS value.
    held: HashMap<(Place, String), HashSet<String>>,
    /// Each namespace's name in its container, by its member scope, which
    /// the declarations that merge share: one a block keeps to itself is
    /// numbered past another of its name, as a type is.
    namespace_names: HashMap<ScopeId, String>,
    /// The JS name of the namespace at each place.
    namespaces: HashMap<Place, String>,
    /// The functions and variables each namespace declares, by its place
    /// and their JS names.
    namespace_values: HashSet<(Place, String)>,
    /// The module and first segment of each value a `@js(new = ...)`
    /// constructor runs, which the module keeps exporting.
    new_values: HashSet<(String, String)>,
    diagnostics: Vec<String>,
    unlowered: Vec<Unlowered>,
    stray_tags: Vec<StrayTag>,
    redeclared: Vec<String>,
    /// The constants a tag states the scalar of, each an error where the
    /// IR has its getter instead.
    stated: Vec<StatedConstant>,
}

/// A type parameter by declaration and index.
pub(crate) type LitParam = (Place, String, usize);

/// What lowering an alias's own type for its declaration finds. The
/// declaration adds nothing else to the IR, so its type states only what
/// the uses already declare.
#[derive(Default)]
pub(crate) struct Stating {
    /// What the type would add: a lib type's stub, an error enum.
    pub lacks: Option<String>,
    /// The warnings of its lowering, reported once the alias is declared.
    pub warnings: Vec<String>,
    /// The aliases it's the first to name, declared with it.
    pub named: Vec<(TypeId, abi::Alias)>,
}

impl<'a> Lowerer<'a> {
    fn new(
        module: &'a Module,
        gctx: &'a GlobalContext,
        opts: &'a Options,
        left_out: &'a LeftOut,
    ) -> Self {
        let lib_types = lib_types(&opts.with);
        Lowerer {
            module,
            gctx,
            opts,
            exported: Vec::new(),
            info: HashMap::new(),
            declared: HashSet::new(),
            alias_places: HashMap::new(),
            kept: HashMap::new(),
            fn_aliases: HashSet::new(),
            unions: HashMap::new(),
            union_aliases: HashMap::new(),
            aliases: Vec::new(),
            aliased: HashSet::new(),
            left_out,
            renames: Vec::new(),
            stating: None,
            class_values: Vec::new(),
            exported_names: HashMap::new(),
            classes: HashSet::new(),
            tested: HashSet::new(),
            decided: Default::default(),
            // A synthesized name mustn't shadow a lib's global (`Object`).
            taken: opts
                .with
                .iter()
                .flat_map(|l| l.items.iter().filter_map(abi::Decl::name))
                .collect(),
            globals: Container::default(),
            modules: IndexMap::new(),
            stubs: IndexMap::new(),
            reached: Default::default(),
            nowhere: indexmap::IndexSet::new(),
            requires_nothing: Vec::new(),
            records: Default::default(),
            keyed: Vec::new(),
            lib_written: lib_written(&opts.with, &lib_types),
            lib_types,
            merged: HashMap::new(),
            with_used: HashSet::new(),
            synth: HashMap::new(),
            enums: HashSet::new(),
            made_up: HashSet::new(),
            pulled: indexmap::IndexSet::new(),
            literals: HashMap::new(),
            bounds_used: HashSet::new(),
            hides: Vec::new(),
            pending_assoc: HashMap::new(),
            assoc_names: HashMap::new(),
            assocs: HashMap::new(),
            lit_args: HashMap::new(),
            passed: Vec::new(),
            folded: HashMap::new(),
            held: HashMap::new(),
            namespace_names: HashMap::new(),
            namespaces: HashMap::new(),
            namespace_values: HashSet::new(),
            new_values: HashSet::new(),
            diagnostics: Vec::new(),
            unlowered: Vec::new(),
            stray_tags: Vec::new(),
            redeclared: Vec::new(),
            stated: Vec::new(),
        }
    }

    /// In lib mode, whether `id` is a root declaration, by its global path.
    pub(crate) fn is_root(&self, id: TypeId) -> bool {
        let Some(lib) = &self.opts.lib else {
            return true;
        };
        let (module, path) = match (self.info.get(&id), &self.gctx.get_type(id).kind) {
            (Some(i), _) => {
                let mut path = i.place.ns.clone();
                path.push(i.name.clone());
                (i.place.module.clone(), path)
            }
            (None, TypeKind::TypeAlias(_)) => self.alias_key(id),
            _ => return false,
        };
        module.is_none() && lib.roots.contains(&path.join("."))
    }

    /// Whether `id`, at `place`, belongs in the output: in lib mode, a
    /// root or a namespace holding one.
    fn in_lib(&self, id: TypeId, place: &Place) -> bool {
        if self.merged.contains_key(&id) {
            return false;
        }
        let Some(lib) = &self.opts.lib else {
            return true;
        };
        match &self.gctx.get_type(id).kind {
            TypeKind::Namespace(ns) => {
                let mut path = place.ns.clone();
                path.push(ns.name.clone());
                let prefix = format!("{}.", path.join("."));
                place.module.is_none() && lib.roots.iter().any(|r| r.starts_with(&prefix))
            }
            _ => self.is_root(id),
        }
    }

    /// In lib mode, has the enum at `key` emitted if it's outside the roots.
    pub(crate) fn pull(&mut self, key: (Option<String>, Vec<String>)) {
        let Some(lib) = &self.opts.lib else {
            return;
        };
        let emitted =
            self.pulled.contains(&key) || key.0.is_none() && lib.roots.contains(&key.1.join("."));
        if !emitted && self.lacks(|| format!("the enum `{}`", key.1.join("."))) {
            return;
        }
        self.pulled.insert(key);
    }

    fn emit_pulled(&mut self) {
        let mut done = 0;
        while done < self.pulled.len() {
            let key = self.pulled[done].clone();
            done += 1;
            let found = self.info.iter().find_map(|(&id, i)| {
                let mut path = i.place.ns.clone();
                path.push(i.name.clone());
                (i.place.module == key.0 && path == key.1 && !self.is_root(id))
                    .then(|| (id, i.place.clone()))
            });
            if let Some((id, place)) = found {
                self.decl(id, &place);
            }
        }
    }

    pub(crate) fn warn(&mut self, message: impl Into<String>) {
        let message = message.into();
        if let Some(stating) = &mut self.stating {
            stating.warnings.push(message);
        } else if !self.diagnostics.contains(&message) {
            self.diagnostics.push(message);
        }
    }

    /// [`Self::warn`], of a declaration left out of the IR: `name` of the
    /// class or interface `cx` is in, or at its place.
    pub(crate) fn unlowered(&mut self, cx: &types::Tcx, name: Option<&str>, message: String) {
        self.unlowered.push(Unlowered {
            owner: cx.declared(),
            name: name.map(Into::into),
            message: message.clone(),
        });
        self.warn(message);
    }

    /// Whether an alias's own type is being lowered, which records `what`
    /// the type would add to the IR instead of adding it.
    pub(crate) fn lacks(&mut self, what: impl FnOnce() -> String) -> bool {
        match &mut self.stating {
            Some(stating) => {
                stating.lacks.get_or_insert_with(what);
                true
            }
            None => false,
        }
    }

    /// Run `f` lowering an alias's own type.
    pub(crate) fn stating<T>(&mut self, f: impl FnOnce(&mut Self) -> T) -> (T, Stating) {
        let outer = self.stating.replace(Stating::default());
        let out = f(self);
        let own = std::mem::replace(&mut self.stating, outer);
        (out, own.unwrap_or_default())
    }

    /// Record every type declaration's IR name and place before lowering,
    /// so references resolve to it wherever they appear.
    fn index(&mut self) {
        for c in &self.opts.provides.classes {
            self.taken.claim(&c.decl.name);
            self.declared.insert((None, vec![c.decl.name.clone()]));
        }
        let ids = self.module.types.clone();
        let merged = ids.iter().copied().filter(|id| self.merges(*id));
        self.merged = merged.map(|id| (id, self.built_in(id))).collect();
        for &id in &ids {
            if let (true, TypeKind::Interface(i)) =
                (self.merged.contains_key(&id), &self.gctx.get_type(id).kind)
            {
                self.added(id, i);
            }
        }
        for id in ids {
            let place = Place::of(&self.gctx.get_type(id).module_context);
            self.index_decl(id, &place);
        }
        for (_, root) in &self.module.file_roots {
            self.index_renames(root.exports, &Place::default());
        }
    }

    /// Whether the declaration `id` adds to one the input is read beside,
    /// as TypeScript merges the blocks of an interface: a global
    /// interface with no JS value of its own, named as a lib's class or
    /// interface or as a type of TypeScript's own lib the producer reads
    /// with no declaration. An input read beside no lib is its own
    /// environment, and so is a lib for its roots.
    fn merges(&self, id: TypeId) -> bool {
        let decl = self.gctx.get_type(id);
        let TypeKind::Interface(i) = &decl.kind else {
            return false;
        };
        let global = matches!(decl.module_context, ModuleContext::Global);
        let root = self
            .opts
            .lib
            .as_ref()
            .is_some_and(|lib| lib.roots.contains(&i.js_name));
        let of_a_lib = matches!(self.lib_types.get(&i.js_name), Some((_, _, Some(_))));
        global
            && i.construct.is_empty()
            && !self.opts.with.is_empty()
            && !root
            && (of_a_lib || Self::reads_undeclared(&i.js_name))
    }

    /// The built-in of the model that the global declaration `id` took
    /// the name of.
    fn built_in(&self, id: TypeId) -> Option<TypeId> {
        let name = crate::parse::declaration_name(&self.gctx.get_type(id).kind)?;
        let global = self.module.global_scope;
        self.gctx.builtin_type_ids.iter().copied().find(|b| {
            let decl = self.gctx.get_type(*b);
            decl.scope_id == global
                && crate::parse::declaration_name(&decl.kind).as_ref() == Some(&name)
        })
    }

    /// Whether `id` is no declaration of the input's: a built-in of the
    /// model, or one of the input's blocks that adds to a lib's.
    pub(crate) fn builtin(&self, id: TypeId) -> bool {
        self.gctx.builtin_type_ids.contains(&id) || self.merged.contains_key(&id)
    }

    /// The warning of what the merged interface `i` adds to the lib's,
    /// which no IR form states.
    fn added(&mut self, id: TypeId, i: &InterfaceDecl) {
        let mut names: Vec<String> = Vec::new();
        let keyed = self.symbol_members(id, &i.js_name);
        for m in i.members.iter().chain(&keyed) {
            let name = match m {
                Member::Getter(g) => g.js_name.clone(),
                Member::Setter(s) => s.js_name.clone(),
                Member::Method(m) => m.js_name.clone(),
                Member::IndexSignature(_) => "[index]".to_string(),
                _ => continue,
            };
            if !names.contains(&name) {
                names.push(name);
            }
        }
        if !i.call.is_empty() {
            names.push("(call)".to_string());
        }
        if names.is_empty() {
            return;
        }
        let names: Vec<String> = names.iter().map(|n| format!("`{n}`")).collect();
        self.warn(format!(
            "`{}` adds to the lib's `{}`, which the IR has no form for: {} left out",
            i.js_name,
            i.js_name,
            match &names[..] {
                [one] => format!("{one} is"),
                _ => format!("{} are", names.join(", ")),
            }
        ));
    }

    fn index_decl(&mut self, id: TypeId, place: &Place) {
        if self.merged.contains_key(&id) {
            return;
        }
        let decl = self.gctx.get_type(id);
        let js_name = match &decl.kind {
            TypeKind::Namespace(ns) => {
                let inner = place.child(&self.namespace_name(place, id, ns));
                for &child in &ns.declarations {
                    if let TypeKind::Function(FunctionDecl { js_name, .. })
                    | TypeKind::Variable(VariableDecl { js_name, .. }) =
                        &self.gctx.get_type(child).kind
                    {
                        self.namespace_values
                            .insert((inner.clone(), js_name.clone()));
                    }
                    // A nested namespace is named before its members are.
                    let nested = matches!(self.gctx.get_type(child).kind, TypeKind::Namespace(_));
                    let exported = self.exported_as(ns, child).filter(|_| nested);
                    if let Some(name) = exported.into_iter().flatten().next() {
                        self.exported_names.insert(child, name);
                    }
                    self.index_decl(child, &inner);
                }
                self.index_renames(ns.child_scope, &inner);
                return;
            }
            TypeKind::Class(c) => &c.js_name,
            TypeKind::Interface(i) => &i.js_name,
            TypeKind::DiscriminatedUnion(d) => &d.js_name,
            TypeKind::StringEnum(e) => &e.name,
            TypeKind::NumericEnum(e) => &e.name,
            TypeKind::TsEnum(e) => &e.name,
            TypeKind::TypeAlias(_) => {
                self.alias_places.insert(id, place.clone());
                let left_out = self.left_out.aliases.contains_key(&id);
                if self.written_alias(id) && self.is_root(id) && !left_out {
                    self.aliased.insert(self.alias_key(id));
                }
                return;
            }
            TypeKind::Function(_) | TypeKind::Variable(_) => return,
        };
        if self.info.contains_key(&id) {
            return;
        }
        // A set of literals an evaluated type left is written where it's
        // used, and declares nothing.
        if matches!(&decl.kind, TypeKind::StringEnum(e) if types::undeclared(e)) {
            return;
        }
        // Module blocks keep their own locals, so two declarations of one
        // name can share a module.
        let name = names::unique(&names::escape_type(js_name), |n| {
            let mut path = place.ns.clone();
            path.push(n.to_string());
            self.declared.contains(&(place.module.clone(), path))
        });
        let mut path = place.ns.clone();
        path.push(name.clone());
        match &decl.kind {
            TypeKind::Class(_) => {
                self.classes.insert((place.module.clone(), path.clone()));
            }
            TypeKind::Interface(_) | TypeKind::DiscriminatedUnion(_) if self.is_tested(id) => {
                self.tested.insert((place.module.clone(), path.clone()));
            }
            TypeKind::StringEnum(e) => {
                let key = (place.module.clone(), path.clone());
                match literal_alias(e) {
                    Some(union) => self.union_aliases.insert(key.clone(), union),
                    None => self.enums.insert(key.clone()).then_some(abi::Type::Unit),
                };
                self.literals.insert(key, types::literals(e));
            }
            TypeKind::NumericEnum(_) | TypeKind::TsEnum(_) => {
                self.enums.insert((place.module.clone(), path.clone()));
            }
            _ => {}
        }
        self.declared.insert((place.module.clone(), path));
        self.taken.claim(&name);
        self.info.insert(
            id,
            DeclInfo {
                place: place.clone(),
                name,
            },
        );
    }

    /// The name of the namespace `id` in the container at `place`.
    fn namespace_name(&mut self, place: &Place, id: TypeId, ns: &NamespaceDecl) -> String {
        if let Some(name) = self.namespace_names.get(&ns.child_scope) {
            return name.clone();
        }
        let name = names::unique(&ns.name, |n| self.namespaces.contains_key(&place.child(n)));
        let js = self.exported_names.get(&id).unwrap_or(&ns.name).clone();
        self.namespaces.insert(place.child(&name), js);
        self.namespace_names.insert(ns.child_scope, name.clone());
        name
    }

    fn container(&mut self, place: &Place) -> &mut Container {
        let root = match &place.module {
            None => &mut self.globals,
            Some(m) => self.modules.entry(m.clone()).or_default(),
        };
        root.at(&place.ns)
    }

    /// States `stated`, of one more block of the namespace at `inner`.
    fn state_namespace(&mut self, inner: &Place, stated: &Stated) {
        match &mut self.container(inner).stated {
            Some(all) => all.merge(stated),
            all => *all = Some(stated.clone()),
        }
    }

    fn push(&mut self, place: &Place, decl: abi::Decl) {
        let entries = &mut self.container(place).entries;
        // A redeclared `var` lowers to the same members again.
        let repeat = matches!(decl, abi::Decl::Member(_))
            && entries
                .iter()
                .any(|e| matches!(e, Entry::Decl(d) if **d == decl));
        if !repeat {
            entries.push(Entry::Decl(Box::new(decl)));
        }
    }

    fn decl(&mut self, id: TypeId, place: &Place) {
        let decl = self.gctx.get_type(id);
        let doc = names::doc(&decl.doc);
        match &decl.kind {
            TypeKind::Namespace(ns) => {
                let inner = place.child(&self.namespace_name(place, id, ns));
                let fold = self.folds_into_class(place, &ns.name);
                let stated = Stated::of(&decl.doc);
                // Make the namespace's container now, so it keeps its place
                // among its siblings.
                self.state_namespace(&inner, &stated);
                for &child in &ns.declarations {
                    let Some(names) = self.exported_as(ns, child) else {
                        continue;
                    };
                    if fold && self.fold(child, place, &ns.name, &names, &stated.features) {
                        continue;
                    }
                    if !self.in_lib(child, &inner) {
                        continue;
                    }
                    match self.values(child, &inner, false, &names) {
                        Some(members) => {
                            for o in members {
                                self.push(&inner, abi::Decl::Member(o.member));
                            }
                        }
                        None => {
                            if let Some(name) = names.into_iter().next() {
                                self.exported_names.insert(child, name);
                            }
                            self.decl(child, &inner);
                        }
                    }
                }
            }
            TypeKind::Class(c) => {
                let class = self.class(id, c, doc);
                self.push(place, abi::Decl::Class(class));
            }
            TypeKind::Interface(i) => {
                let class = self.interface(id, i, doc);
                self.push(place, abi::Decl::Class(class));
            }
            TypeKind::DiscriminatedUnion(d) => {
                let class = self.discriminated_union(id, d, doc);
                self.push(place, abi::Decl::Class(class));
            }
            TypeKind::StringEnum(e) => match (literal_alias(e), self.info.get(&id)) {
                (_, None) => {}
                (Some(ty), Some(info)) => {
                    let alias = abi::Alias {
                        meta: abi::Meta {
                            doc,
                            ..abi::Meta::default()
                        },
                        name: info.name.clone(),
                        tparams: Vec::new(),
                        ty,
                    };
                    self.push(place, abi::Decl::Alias(alias));
                }
                (None, Some(_)) => {
                    let e = self.string_enum(id, e, doc);
                    self.push(place, abi::Decl::Enum(e));
                }
            },
            TypeKind::NumericEnum(e) => {
                let e = self.numeric_enum(id, e, doc);
                self.push(place, abi::Decl::Enum(e));
            }
            TypeKind::TsEnum(e) => {
                self.warn(format!("enum `{}`: unevaluated TS enum skipped", e.name));
            }
            TypeKind::Function(f) => {
                let members = self.function(f, place, doc);
                for o in members {
                    self.push(place, abi::Decl::Member(o.member));
                }
            }
            TypeKind::Variable(v) if self.is_alias_class(v, decl.scope_id, place) => {
                self.class_values.push((id, place.clone()));
            }
            TypeKind::Variable(v) => {
                let members = self.variable(v, decl.scope_id, place, doc, false);
                for o in members {
                    self.push(place, abi::Decl::Member(o.member));
                }
            }
            // Uses read through an alias, or declare it at the first that
            // names it, so its declaration waits for them.
            TypeKind::TypeAlias(_) => self.aliases.push(id),
        }
    }

    /// The names JS has the function, variable, class or namespace `id` by
    /// where they are not its own alone: each the namespace `ns` exports it
    /// under, its own first. None for a function or variable `ns` doesn't
    /// export, which its block keeps to itself.
    fn exported_as(&self, ns: &NamespaceDecl, id: TypeId) -> Option<Vec<String>> {
        let (own, value) = match &self.gctx.get_type(id).kind {
            TypeKind::Function(f) => (&f.js_name, true),
            TypeKind::Variable(v) => (&v.js_name, true),
            TypeKind::Class(c) => (&c.js_name, false),
            TypeKind::Namespace(n) => (&n.name, false),
            _ => return Some(Vec::new()),
        };
        // An export names what its local name declares in the scope binding
        // it: the block's for a specifier, the namespace's for an `export`
        // of the declaration's own.
        let mut names: Vec<&str> = (self.gctx.exports.bindings(ns.child_scope))
            .filter(|&(public, local, scope)| {
                local == own
                    && self.gctx.declarations(scope, local).contains(&id)
                    && ts_gen_abi::text::is_ident(public)
            })
            .map(|(public, ..)| public)
            .collect();
        names.sort_by_key(|&n| n != own);
        match names[..] {
            [] if value => None,
            [] => Some(Vec::new()),
            [name] if name == own => Some(Vec::new()),
            _ => Some(names.into_iter().map(String::from).collect()),
        }
    }

    /// The function or variable `id` under each of `names`. None for
    /// another declaration, or without a name: [`Self::decl`] has it.
    fn values(
        &mut self,
        id: TypeId,
        place: &Place,
        is_static: bool,
        names: &[String],
    ) -> Option<Vec<callables::Overload>> {
        let decl = self.gctx.get_type(id);
        if names.is_empty() {
            return None;
        }
        let mut out = Vec::new();
        for name in names {
            let doc = names::doc(&decl.doc);
            match &decl.kind {
                TypeKind::Function(f) => {
                    let f = crate::ir::FunctionDecl {
                        js_name: name.clone(),
                        ..f.clone()
                    };
                    out.extend(self.function(&f, place, doc));
                }
                TypeKind::Variable(v) if !self.is_alias_class(v, decl.scope_id, place) => {
                    let v = VariableDecl {
                        js_name: name.clone(),
                        ..v.clone()
                    };
                    out.extend(self.variable(&v, decl.scope_id, place, doc, is_static));
                }
                _ => return None,
            }
        }
        Some(out)
    }

    /// Whether `place` declares a class or `enum` named `name`, whose
    /// same-named namespace folds into its statics.
    fn folds_into_class(&self, place: &Place, name: &str) -> bool {
        let mut path = place.ns.clone();
        path.push(names::escape_type(name));
        let key = (place.module.clone(), path);
        self.classes.contains(&key) || self.enums.contains(&key)
    }

    /// Fold a namespace member into the statics of the class it merges
    /// with, where it keeps the namespace's `features`. Returns whether
    /// `id` was folded.
    fn fold(
        &mut self,
        id: TypeId,
        place: &Place,
        class: &str,
        names: &[String],
        features: &[String],
    ) -> bool {
        let decl = self.gctx.get_type(id);
        let (said, stated) = (self.unlowered.len(), self.stated.len());
        let doc = names::doc(&decl.doc);
        let members = match (self.values(id, place, true, names), &decl.kind) {
            (Some(members), _) => members,
            (None, TypeKind::Function(f)) => self.function(f, place, doc),
            (None, TypeKind::Variable(v)) => self.variable(v, decl.scope_id, place, doc, true),
            _ => return false,
        };
        // The namespace declares it, though it lowers beside the class.
        for u in &mut self.unlowered[said..] {
            u.owner.path.push(class.to_string());
        }
        for c in &mut self.stated[stated..] {
            c.class = Some((names::escape_type(class), class.to_string()));
        }
        let members = members
            .into_iter()
            .map(|mut o| {
                o.member.is_static = true;
                o.member.meta.attrs.feature = features.to_vec();
                o
            })
            .collect::<Vec<_>>();
        self.folded
            .entry((place.clone(), names::escape_type(class)))
            .or_default()
            .extend(members);
        true
    }

    /// Lower `--provides` into exports: a top-level function is exported
    /// on its own, and one inside an object into an exported namespace.
    fn provide(&mut self) {
        #[derive(Default)]
        struct Tree {
            members: Vec<callables::Overload>,
            children: IndexMap<String, Tree>,
        }
        let mut root = Tree::default();
        for f in &self.opts.provides.fns {
            let leaf = f.leaf().to_string();
            let mut cx = types::Tcx::new(f.scope, &Place::default(), &leaf);
            cx.export = true;
            let members = self.callable(
                callables::Form::Method(leaf),
                false,
                &[],
                callables::Sig {
                    params: &f.params,
                    scope: f.scope,
                },
                Some(&f.return_type),
                &crate::ir::Throws::None,
                f.doc.clone(),
                &cx,
            );
            let mut node = &mut root;
            for seg in &f.path[..f.path.len() - 1] {
                node = node.children.entry(seg.clone()).or_default();
            }
            node.members.extend(members);
        }
        fn emit(tree: Tree, top: bool, diags: &mut Vec<String>) -> Vec<abi::Decl> {
            let mut members = tree.members;
            callables::resolve_conflicts(&mut members, diags);
            let mut out: Vec<abi::Decl> = members
                .into_iter()
                .map(|mut o| {
                    o.member.export = top;
                    abi::Decl::Member(o.member)
                })
                .collect();
            for (name, child) in tree.children {
                out.push(abi::Decl::Namespace(abi::Namespace {
                    meta: abi::Meta::default(),
                    export: top,
                    name,
                    items: emit(child, false, diags),
                }));
            }
            out
        }
        self.exported = emit(root, true, &mut self.diagnostics);
        for c in &self.opts.provides.classes {
            let class = self.export_class(&c.decl, c.doc.clone());
            self.exported.push(abi::Decl::Class(class));
        }
    }

    /// Declare the aliases, now that every use is lowered and every other
    /// name is settled. Returns each alias left out that a path was
    /// written around, with its warning.
    fn state_aliases(&mut self) -> LeftOut {
        self.finish_assoc();
        let mut left = LeftOut::default();
        for id in std::mem::take(&mut self.aliases) {
            if let Some(warning) = self.declare_alias(id) {
                self.warn(warning.clone());
                left.aliases.insert(id, warning);
            }
        }
        for rename in std::mem::take(&mut self.renames) {
            if let Some(warning) = self.declare_rename(&rename) {
                self.warn(warning.clone());
                left.renames.insert(rename.key(), warning);
            }
        }
        let shadowing = |l: &Self, key: &(Option<String>, Vec<String>)| {
            l.aliased.contains(key) && !l.declared.contains(key) && l.shadows(key)
        };
        left.aliases
            .retain(|&id, _| shadowing(self, &self.alias_key(id)));
        left.renames.retain(|key, _| shadowing(self, key));
        for (id, place) in std::mem::take(&mut self.class_values) {
            self.class_value(id, &place);
        }
        left
    }

    /// Whether `v` is `typeof C` beside `type <v> = C` in its scope, `C` a
    /// class: the alias states the class, and the value is the class too.
    fn is_alias_class(&self, v: &VariableDecl, scope: ScopeId, place: &Place) -> bool {
        let cx = types::Tcx::new(scope, place, &v.js_name);
        let class = v
            .type_of
            .as_ref()
            .and_then(|path| self.resolve_id(path, &cx));
        let Some(class) =
            class.filter(|&c| matches!(self.gctx.get_type(c).kind, TypeKind::Class(_)))
        else {
            return false;
        };
        self.alias_places.iter().any(|(&id, at)| {
            let TypeKind::TypeAlias(alias) = &self.gctx.get_type(id).kind else {
                return false;
            };
            at == place
                && alias.name == v.js_name
                && alias.type_params.is_empty()
                && matches!(&alias.target, TypeRef::Reference { segments, generic_args }
                    if generic_args.is_empty()
                        && self.resolve_id(segments, &cx.at(alias.body_scope)) == Some(class))
        })
    }

    /// Leave out a value [`Self::is_alias_class`] found, now that its alias
    /// is declared. One whose alias is left out is lowered after all.
    fn class_value(&mut self, id: TypeId, place: &Place) {
        let decl = self.gctx.get_type(id);
        let TypeKind::Variable(v) = &decl.kind else {
            unreachable!("a variable")
        };
        let name = names::escape_type(&v.js_name);
        let stated = self.container(place).synth.iter().any(|d| {
            matches!(d, abi::Decl::Alias(a) if a.name == name && matches!(a.ty, abi::Type::Named(_)))
        });
        if stated {
            let cx = types::Tcx::new(decl.scope_id, place, &v.js_name);
            let message = format!(
                "`{0}`: `typeof {1}` is the class the alias `{0}` names, so the value is not lowered",
                v.js_name,
                v.type_of.as_deref().unwrap_or_default().join(".")
            );
            self.unlowered(&cx, Some(&v.js_name), message);
        } else {
            let doc = names::doc(&decl.doc);
            for o in self.variable(v, decl.scope_id, place, doc, false) {
                self.push(place, abi::Decl::Member(o.member));
            }
        }
    }

    /// Whether an alias at `path` would shadow a declaration, or a `with`
    /// lib's type: one named by an ending of the path, further out.
    fn shadows(&self, (module, path): &(Option<String>, Vec<String>)) -> bool {
        (0..path.len()).any(|at| {
            let name = &path[at..];
            let declared = |module: &Option<String>, ns: &[String]| {
                let full = [ns, name].concat();
                self.declared.contains(&(module.clone(), full))
            };
            let inner = module.is_some() || at > 0;
            (0..at).any(|k| declared(module, &path[..k]))
                || module.is_some() && declared(&None, &[])
                || inner && self.lib_types.contains_key(&name.join("."))
        })
    }

    fn finish(mut self) -> Lowered {
        for (key, _) in &self.opts.bounds {
            if !self.bounds_used.contains(key) {
                self.diagnostics.push(format!(
                    "`--bound {key}` names no type parameter, so it is unused"
                ));
            }
        }
        let mut items = Vec::new();
        let globals = std::mem::take(&mut self.globals);
        self.assemble(globals, &Place::default(), &mut items);
        items.append(&mut self.exported);
        for (spec, c) in std::mem::take(&mut self.modules) {
            let place = Place {
                module: Some(spec.clone()),
                ns: Vec::new(),
            };
            let mut inner = Vec::new();
            self.assemble(c, &place, &mut inner);
            // A declaration that isn't lowered, such as an uncallable
            // function, has nothing to export.
            let exports = self.exports(&spec).and_then(|es| {
                let es: Vec<_> = es
                    .into_iter()
                    .filter(|e| {
                        inner
                            .iter()
                            .any(|d| has_value(d) && js_names(d).any(|n| n == e.name))
                            || self.new_values.contains(&(spec.clone(), e.name.clone()))
                    })
                    .collect();
                (!es.is_empty()).then_some(es)
            });
            type_only(&mut inner, exports.as_deref().unwrap_or_default());
            let blocks = self.gctx.scopes.module_docs(&spec).iter().map(Stated::of);
            let stated = blocks.reduce(|mut all, later| {
                all.merge(&later);
                all
            });
            items.push(abi::Decl::Module(abi::Module {
                meta: abi::Meta {
                    doc: stated.unwrap_or_default().onto(&None),
                    ..Default::default()
                },
                spec,
                items: inner,
                exports,
            }));
        }
        let records = std::mem::take(&mut self.records);
        for &name in &records {
            let key = if name == "Record" {
                abi::Type::Str
            } else {
                abi::Type::Scalar(abi::Scalar::U32)
            };
            let value = abi::Type::named(["V"]);
            items.push(abi::Decl::Class(abi::Class {
                assoc: Vec::new(),
                meta: abi::Meta::default(),
                kind: abi::ClassKind::Interface,
                type_level: false,
                export: false,
                name: name.to_string(),
                tparams: vec![abi::TypeParam {
                    name: "V".into(),
                    bound: None,
                    default: None,
                }],
                extends: Vec::new(),
                implements: Vec::new(),
                members: callables::index_members(
                    key,
                    abi::Type::Nullable(Box::new(value.clone()), false),
                    Some(value),
                    false,
                ),
            }));
        }
        let stubs = std::mem::take(&mut self.stubs);
        let arities: HashMap<&str, usize> =
            stubs.iter().map(|(n, (_, a))| (n.as_str(), *a)).collect();
        let globals = records
            .iter()
            .copied()
            .chain(stubs.keys().map(String::as_str));
        let made_up: HashSet<Location> = globals
            .map(|name| (None, vec![name.to_string()]))
            .chain(std::mem::take(&mut self.made_up))
            .map(|(module, mut path)| {
                let (_, ns) = path.split_last_mut().unwrap();
                ns.iter_mut().for_each(|s| *s = names::escape_type(s));
                Location { module, path }
            })
            .collect();
        walk::decls(&mut items, &mut |r| {
            pad::type_ref(r, &arities);
            // Bare, a lone name the text quotes is a literal type (§3).
            if matches!(&r.path.segments[..], [s] if !ts_gen_abi::text::is_ident(s)) {
                r.path.base = abi::Base::Root;
            }
        });
        for (name, (kind, arity)) in stubs {
            items.push(abi::Decl::Class(abi::Class {
                assoc: Vec::new(),
                meta: abi::Meta::default(),
                kind,
                type_level: false,
                export: false,
                name,
                tparams: names::stub_tparams(arity),
                extends: Vec::new(),
                implements: Vec::new(),
                members: Vec::new(),
            }));
        }
        let mut root = Place::default().owner(None);
        self.one_values(&mut items, &mut root);
        name_values_apart(&mut items);
        self.stated_getters(&items);
        let mut ir = abi::Ir {
            lib: self.opts.lib.as_ref().map(|l| l.name.clone()),
            with: self
                .opts
                .with
                .iter()
                .filter_map(|l| l.lib.clone())
                .filter(|n| self.with_used.contains(n))
                .collect(),
            items,
        };
        for warning in settle_heritage(&mut ir, &self.opts.with) {
            self.warn(warning);
        }
        // An overload `settle_unions` leaves to derive names nothing the
        // one it derives from doesn't.
        unnamed::sweep(&mut ir, &self.opts.with, &made_up);
        // What the parse makes up stays, named or not: the declaration of
        // a type it evaluates, the interface of one written in place.
        let mut derived = made_up.clone();
        let gctx = self.gctx;
        let parsed = (gctx.evaluated_type_ids.iter()).chain(&gctx.hoisted_type_ids);
        let parsed = parsed.filter_map(|id| self.info.get(id));
        derived.extend(parsed.map(|info| info.place.owner(Some(&info.name))));
        for name in std::mem::take(&mut self.nowhere) {
            let stays = |d: &abi::Decl| matches!(d, abi::Decl::Class(c) if c.name == name);
            if ir.items.iter().any(stays) {
                self.warn(format!(
                    "`{name}` is declared nowhere in the input, so it is an empty class"
                ));
            }
        }
        settle_unions(&mut ir, &self.opts.with);
        self.type_exports(&mut ir);
        // Where the arms a read can't tell apart are warned of, ahead of
        // what naming the unions warns of.
        let reads = self.diagnostics.len();
        let declared = unnamed::declared(&ir);
        let (warnings, written) = kinds::name_unions(&mut ir, &self.opts.with);
        // An enum declared here is made up: an alias's own is where the
        // alias was.
        derived.extend(
            unnamed::declared(&ir)
                .into_iter()
                .filter(|at| !declared.contains(at)),
        );
        for warning in warnings {
            self.warn(warning);
        }
        let fields = one_fields(&ir, &self.opts.with);
        let one = |s: &abi::Member, g: &abi::Member| fields.contains(&(addr(s), addr(g)));
        let diagnostics = &mut self.diagnostics;
        walk::classes(&mut ir.items, &mut |c| {
            callables::accessors_apart(&mut c.members, &one, diagnostics)
        });
        for warning in order::arms(&mut ir, &self.opts.with) {
            self.warn(warning);
        }
        refine::arms(&mut ir, &self.opts.with);
        // Once every pass above has run: which interfaces the IR has, and
        // which have a JS value of their own, is read from it. The reads
        // below are of what is left, so a map warns of none.
        let lib_roots = self.opts.lib.iter().flat_map(|l| &l.roots);
        let roots: Vec<String> = lib_roots.chain(&self.opts.roots).cloned().collect();
        let [mut maps, heirs, of_libs] = self.maps(&ir, &roots);
        if !self.opts.type_interfaces {
            // What extends a lib's map is one by the lib's statement.
            maps.retain(|map| of_libs.contains(map));
        }
        let lost = state_maps(&mut ir, &maps, &heirs);
        let built = std::mem::take(&mut self.requires_nothing);
        let gone = built.into_iter().filter(|b| maps.contains(&b.0));
        let gone: Vec<String> = gone.map(|b| b.1).collect();
        let kept = |d: &String| !gone.contains(d);
        let reads = self.diagnostics[..reads].iter().filter(|d| kept(d)).count();
        self.diagnostics.retain(kept);
        for warning in lost {
            self.warn(warning);
        }
        unnamed::sweep(&mut ir, &self.opts.with, &made_up);
        let mut found = indistinct_reads(&ir, &self.opts.with, false, &written);
        let mut seen = HashSet::new();
        found.retain(|w| !self.diagnostics.contains(w) && seen.insert(w.clone()));
        self.diagnostics.splice(reads..reads, found);
        for warning in indistinct_reads(&ir, &self.opts.with, true, &HashMap::new()) {
            self.warn(warning);
        }
        walk::metas(&mut ir.items, &mut state);
        unnamed::features(&mut ir, &self.opts.with, &derived);
        Lowered {
            ir,
            diagnostics: self.diagnostics,
            // A redeclared `var` is left out again.
            unlowered: IndexSet::<Unlowered>::from_iter(self.unlowered)
                .into_iter()
                .collect(),
            stray_tags: self.stray_tags,
            redeclared: self.redeclared,
        }
    }

    /// The interfaces of `ir` the source reads as a map alone
    /// ([`crate::parse::maps`]), those of them that are one for the
    /// lib's map they extend alone, and every interface that extends a
    /// lib's map. `roots` are declarations a value is one of whatever
    /// reads them.
    fn maps(&self, ir: &abi::Ir, roots: &[String]) -> [HashSet<Location>; 3] {
        use ts_gen_abi::reach;
        use ts_gen_abi::resolve::{Target, TypeDecl};
        let libs: Vec<&abi::Ir> = self.opts.with.iter().collect();
        let symbols = Symbols::with_libs(ir, &libs);
        let mut stated = HashMap::new();
        let mut at = Location {
            module: None,
            path: Vec::new(),
        };
        interfaces(&ir.items, &mut at, &mut stated);
        let located = |id: &TypeId| self.info.get(id).map(|i| i.place.location(&i.name));
        let named = roots
            .iter()
            .filter_map(|spec| root_named(ir, &symbols, spec));
        let named: HashSet<Location> = named.collect();
        // What exists at runtime, and what the IR states as no interface:
        // a class, an interface with a JS value of its own.
        let mut real = HashSet::new();
        let mut ids = HashMap::new();
        let shared: HashSet<TypeId> = self.merged.keys().copied().collect();
        for (id, decl) in self.gctx.iter_types() {
            let Some(loc) = located(&id) else {
                continue;
            };
            let whole = match (&decl.kind, stated.get(&loc)) {
                (TypeKind::Interface(_), Some(c)) => reach::is_real(c) || named.contains(&loc),
                (TypeKind::Interface(_), None) | (TypeKind::Class(_), _) => true,
                _ => named.contains(&loc),
            };
            if whole {
                real.insert(id);
            }
            if matches!(decl.kind, TypeKind::Interface(_)) {
                ids.insert(loc, id);
            }
        }
        // An interface that extends a lib's `type interface` is no value
        // either, and nor is what extends it in turn: the lib binds
        // nothing of its map.
        let mut heirs: HashSet<TypeId> = HashSet::new();
        loop {
            let before = heirs.len();
            for (loc, c) in &stated {
                let cx = loc.context().with_class(c);
                let of_a_map = c.extends.iter().any(|parent| {
                    let Some(Target::Decl(at, decl)) = symbols.resolve(&parent.path, &cx) else {
                        return false;
                    };
                    match (symbols.lib_of(&parent.path, &cx), decl) {
                        (Some(_), TypeDecl::Class(parent)) => parent.type_level,
                        (None, _) => ids.get(at).is_some_and(|id| heirs.contains(id)),
                        _ => false,
                    }
                });
                if let Some(id) = ids.get(loc).filter(|_| of_a_map) {
                    heirs.insert(*id);
                }
            }
            if heirs.len() == before {
                break;
            }
        }
        let read = crate::parse::maps::settle(self.gctx, &real, &heirs, &shared);
        let locate = |ids: &HashSet<TypeId>| -> HashSet<Location> {
            let located = ids.iter().filter_map(located);
            located.filter(|loc| stated.contains_key(loc)).collect()
        };
        [
            locate(&read.interfaces),
            locate(&read.heirs),
            locate(&heirs),
        ]
    }

    /// Reports a `@tw-abi` tag on the numeric literal `literal` of `at`,
    /// which is no constant.
    pub(crate) fn stray_tag(&mut self, tag: AbiTag, literal: f64, at: &str) {
        let scalar = tag.scalar.as_str();
        let message = format!(
            "`@tw-abi {scalar}` on {at}: `{literal}` cannot cross as `{scalar}` (the tag states \
             the scalar of a constant, and this literal is none)"
        );
        if !self.stray_tags.iter().any(|t| t.message == message) {
            self.stray_tags.push(StrayTag {
                message,
                overlaid: tag.overlaid,
            });
        }
    }

    /// Notes a constant of the literal `ty` by each tag that states its
    /// scalar: `name`, declared at `place`, a static of `class` by its IR
    /// and JS names.
    pub(crate) fn state(
        &mut self,
        place: &Place,
        class: Option<(String, String)>,
        name: &str,
        ty: &TypeRef,
    ) {
        let TypeRef::NumberLiteral(value, width) = ty else {
            return;
        };
        for tag in &width.0 {
            self.stated.push(StatedConstant {
                place: place.clone(),
                class: class.clone(),
                name: name.into(),
                value: *value,
                tag: *tag,
            });
        }
    }

    /// Reports the tag of each constant that `items` has as the getter of
    /// its literal, where the IR has no constant of it.
    fn stated_getters(&mut self, items: &[abi::Decl]) {
        let stated = std::mem::take(&mut self.stated);
        if stated.is_empty() {
            return;
        }
        let mut getters = HashSet::new();
        let mut at = Location {
            module: None,
            path: Vec::new(),
        };
        callables::value_getters(items, &mut at, &mut getters);
        for c in stated {
            let owner = c.owner();
            let at = match c.class {
                Some((_, js)) => format!("`{js}.{}`", c.name),
                None => format!("`{}`", c.place.written(&c.name)),
            };
            if getters.contains(&(owner, c.name)) {
                self.stray_tag(c.tag, c.value, &at);
            }
        }
    }

    /// The scalars that the tags of the declarations of one constant
    /// state, each once: `name` of `value`, at `owner`.
    fn stated_scalars(
        &self,
        owner: &Location,
        name: &str,
        value: &abi::Literal,
    ) -> Vec<abi::Scalar> {
        let mut out = Vec::new();
        let of = |c: &&StatedConstant| {
            c.name == name && crate::ir::number_literal(c.value) == *value && c.owner() == *owner
        };
        for c in self.stated.iter().filter(of) {
            let scalar = c.tag.scalar.scalar();
            if !out.contains(&scalar) {
                out.push(scalar);
            }
        }
        out
    }

    /// [`callables::one_constants`] for the statics of the class or
    /// `enum` named `class` in the IR, at `place`.
    pub(crate) fn one_statics(
        &mut self,
        statics: &mut Vec<callables::Overload>,
        place: &Place,
        class: &str,
    ) {
        let owner = place.owner(Some(class));
        let others = callables::one_constants(
            statics,
            |o| Some(&mut o.member),
            |name, value| self.stated_scalars(&owner, name, value),
        );
        self.report_redeclared(&owner, others);
    }

    /// [`callables::one_constants`] for the values of each namespace and
    /// module of `items`, which are declared at `at`.
    fn one_values(&mut self, items: &mut Vec<abi::Decl>, at: &mut Location) {
        let others = callables::one_constants(
            items,
            |d| match d {
                abi::Decl::Member(m) => Some(m),
                _ => None,
            },
            |name, value| self.stated_scalars(at, name, value),
        );
        self.report_redeclared(at, others);
        for d in items {
            match d {
                abi::Decl::Namespace(n) => {
                    at.path.push(n.name.clone());
                    self.one_values(&mut n.items, at);
                    at.path.pop();
                }
                abi::Decl::Module(m) => {
                    let mut at = Location {
                        module: Some(m.spec.clone()),
                        path: Vec::new(),
                    };
                    self.one_values(&mut m.items, &mut at);
                }
                _ => {}
            }
        }
    }

    /// Reports each constant of `owner` that is declared again with
    /// another value, by its name and the two: the first is the constant.
    fn report_redeclared(
        &mut self,
        owner: &Location,
        others: Vec<(String, abi::Literal, abi::Literal)>,
    ) {
        for (name, first, other) in others {
            let path: Vec<&str> = (owner.path.iter().map(String::as_str))
                .chain([name.as_str()])
                .collect();
            let message = format!(
                "`{}` is declared as `{}` and again as `{}` (a constant has one value, and the \
                 first declared is kept)",
                path.join("."),
                ts_gen_abi::text::print_literal(&first),
                ts_gen_abi::text::print_literal(&other),
            );
            if !self.redeclared.contains(&message) {
                self.redeclared.push(message);
            }
        }
    }

    fn assemble(&mut self, c: Container, place: &Place, out: &mut Vec<abi::Decl>) {
        let Container {
            entries,
            mut namespaces,
            synth,
            stated: _,
        } = c;
        for entry in entries {
            match entry {
                Entry::Decl(d) => {
                    let mut d = *d;
                    if let abi::Decl::Class(class) = &mut d {
                        class.assoc = self.take_assoc(place, &class.name);
                        for (k, p) in class.tparams.iter_mut().enumerate() {
                            let key = (place.clone(), class.name.clone(), k);
                            if let Some(args) = self.lit_args.get(&key) {
                                p.bound = Some(abi::Bound::In(args.clone()));
                            }
                        }
                        let key = (place.clone(), class.name.clone());
                        let folded = self.folded.remove(&key);
                        let held = self.held.remove(&key).unwrap_or_default();
                        let constant =
                            |m: &abi::Member| matches!(m.kind, abi::MemberKind::Const(..));
                        if folded.is_some() || class.members.iter().any(constant) {
                            let folds = folded.is_some();
                            let mut all: Vec<callables::Overload> =
                                std::mem::take(&mut class.members)
                                    .into_iter()
                                    .map(callables::Overload::plain)
                                    .chain(folded.into_iter().flatten())
                                    .collect();
                            if folds {
                                callables::name_constructs(&mut all);
                                self.one_statics(&mut all, place, &class.name);
                            }
                            callables::settle_constants(&mut all, &held);
                            if folds {
                                callables::resolve_conflicts(&mut all, &mut self.diagnostics);
                            }
                            class.members = all.into_iter().map(|o| o.member).collect();
                        }
                    }
                    if let abi::Decl::Enum(e) = &mut d {
                        if let Some(mut statics) =
                            self.folded.remove(&(place.clone(), e.name.clone()))
                        {
                            self.one_statics(&mut statics, place, &e.name);
                            callables::settle_constants(&mut statics, &HashSet::new());
                            callables::resolve_conflicts(&mut statics, &mut self.diagnostics);
                            e.members = statics.into_iter().map(|o| o.member).collect();
                        }
                    }
                    out.push(d);
                }
                Entry::Namespace(name) => {
                    let Some(mut child) = namespaces.shift_remove(&name) else {
                        continue;
                    };
                    let stated = child.stated.take().unwrap_or_default();
                    let mut items = Vec::new();
                    let inner = place.child(&name);
                    self.assemble(child, &inner, &mut items);
                    if !items.is_empty() {
                        let ir = names::escape_type(&name);
                        let js = self.namespaces.get(&inner).unwrap_or(&name);
                        let mut meta = abi::Meta {
                            doc: stated.onto(&None),
                            ..Default::default()
                        };
                        meta.attrs.js.extend(names::rename(&ir, js));
                        out.push(abi::Decl::Namespace(abi::Namespace {
                            meta,
                            export: false,
                            name: ir,
                            items,
                        }));
                    }
                }
            }
        }
        out.extend(synth);
    }

    /// The values of a module block's export list (IR.md §5): each export
    /// names the declaration slot it resolves to. [`Self::type_exports`]
    /// adds the types.
    pub(crate) fn exports(&self, spec: &str) -> Option<Vec<abi::ExportName>> {
        // Each input file of a module is a root of its own.
        let roots = self.module.module_roots.iter().filter(|(s, _)| s == spec);
        let mut out: Vec<abi::ExportName> = Vec::new();
        for (_, root) in roots {
            for (public, local, scope) in self.gctx.exports.bindings(root.exports) {
                let ids = self.gctx.declarations(scope, local);
                let Some(name) = ids.iter().find_map(|&id| self.value_name(id)) else {
                    continue;
                };
                let export = abi::ExportName {
                    alias: (public != name).then(|| public.to_string()),
                    name,
                };
                if !out.contains(&export) {
                    out.push(export);
                }
            }
        }
        (!out.is_empty()).then_some(out)
    }

    /// Adds to each block's export list the types its module exports
    /// (IR.md §5), under each of their names, once the block is as the
    /// IR has it. An entry is the type and the value of its name
    /// together, so one that would name a value its name doesn't export
    /// is left out.
    fn type_exports(&self, ir: &mut abi::Ir) {
        for d in &mut ir.items {
            let abi::Decl::Module(m) = d else { continue };
            let roots = self
                .module
                .module_roots
                .iter()
                .filter(|(s, _)| *s == m.spec);
            let mut list = m.exports.take().unwrap_or_default();
            for (_, root) in roots {
                for (public, local, scope) in self.gctx.exports.bindings(root.exports) {
                    for &id in self.gctx.declarations(scope, local) {
                        let Some(name) = self.exported_type(id, m) else {
                            continue;
                        };
                        let export = abi::ExportName {
                            alias: (public != name).then(|| public.to_string()),
                            name,
                        };
                        let taken = list.iter().any(|e| e.public() == public);
                        let value = m.items.iter().any(|d| export.names(d) && binds_value(d));
                        if !taken && !value {
                            list.push(export);
                        }
                    }
                }
            }
            m.exports = (!list.is_empty()).then_some(list);
        }
    }

    /// The IR name of the type or namespace `id` is at the top level of
    /// the block `m`, where the block declares it.
    fn exported_type(&self, id: TypeId, m: &abi::Module) -> Option<String> {
        let top = |place: &Place| place.module.as_ref() == Some(&m.spec) && place.ns.is_empty();
        let decl = self.gctx.get_type(id);
        let name = match &decl.kind {
            TypeKind::Function(_) | TypeKind::Variable(_) => return None,
            TypeKind::Namespace(n) => {
                top(&Place::of(&decl.module_context)).then(|| names::escape_type(&n.name))?
            }
            TypeKind::TypeAlias(_) if self.written_alias(id) => {
                let (module, mut path) = self.alias_key(id);
                let name = path.pop()?;
                let place = Place { module, ns: path };
                top(&place).then(|| self.kept.get(&id).cloned().unwrap_or(name))?
            }
            TypeKind::TypeAlias(_) => return None,
            _ => {
                let info = self.info.get(&id)?;
                top(&info.place).then(|| info.name.clone())?
            }
        };
        let alias = match &decl.kind {
            TypeKind::TypeAlias(_) => true,
            // An alias of string literals is declared as their union's.
            TypeKind::StringEnum(e) => literal_alias(e).is_some(),
            _ => false,
        };
        let declared = m.items.iter().any(|d| match d {
            abi::Decl::Namespace(n) => {
                matches!(decl.kind, TypeKind::Namespace(_)) && n.name == name
            }
            abi::Decl::Alias(a) => alias && a.name == name,
            abi::Decl::Class(c) => !alias && c.name == name,
            abi::Decl::Enum(e) => !alias && e.name == name,
            abi::Decl::Member(_) | abi::Decl::Module(_) => false,
        });
        declared.then_some(name)
    }

    fn value_name(&self, id: TypeId) -> Option<String> {
        match &self.gctx.get_type(id).kind {
            TypeKind::Class(_) => self.info.get(&id).map(|i| i.name.clone()),
            TypeKind::Function(f) => Some(f.js_name.clone()),
            TypeKind::Variable(v) => Some(v.js_name.clone()),
            TypeKind::Namespace(n) => {
                let name = self.namespace_names.get(&n.child_scope);
                Some(names::escape_type(name.unwrap_or(&n.name)))
            }
            _ => None,
        }
    }
}

/// What `meta`'s doc states ([`Stated`]) as its attributes, out of the
/// doc. An arm has no feature of its own (IR.md §4).
fn state(meta: &mut abi::Meta, arm: bool) {
    let (doc, stated) = Stated::split(meta.doc.as_deref());
    if stated.is_empty() {
        return;
    }
    meta.doc = doc;
    let attrs = &mut meta.attrs;
    if attrs.deprecated.is_none() {
        attrs.deprecated = stated.deprecated.map(|note| abi::Deprecated { note });
    }
    for f in stated.features {
        if !arm && !attrs.feature.contains(&f) {
            attrs.feature.push(f);
        }
    }
}

#[cfg(test)]
mod tests;

/// Renames each value named as a type of its scope, where TypeScript's
/// two namespaces meet in the IR's one (IR.md §4): to its name in lower
/// camel case, numbered past the names the scope has, with its JS name
/// kept. A type's or a namespace's name is had as it is spelled, which is
/// how the IR tells it from a value's, and another value's by its words,
/// which is how a generator tells two values apart. A getter and setter
/// of one value take one name, as an import and an export of one name do.
/// A constant has its JS name alone, so one named as a type is the getter
/// of its literal, as is one that isn't the one property of its name
/// (IR.md §6).
fn name_values_apart(items: &mut Vec<abi::Decl>) {
    let constant = |d: &abi::Decl| matches!(d, abi::Decl::Member(m) if matches!(m.kind, abi::MemberKind::Const(..)));
    let constants: Vec<bool> = items.iter().map(constant).collect();
    let mut members: Vec<&mut abi::Member> = (items.iter_mut())
        .filter_map(|d| match d {
            abi::Decl::Member(m) => Some(m),
            _ => None,
        })
        .collect();
    callables::lone_constants(&mut members);
    // The getter of its literal beside that getter declares it again.
    let mut again = vec![false; items.len()];
    for i in (0..items.len()).filter(|&i| constants[i] && !constant(&items[i])) {
        let abi::Decl::Member(m) = &items[i] else {
            continue;
        };
        again[i] = items.iter().enumerate().any(|(j, d)| {
            j != i
                && !again[j]
                && matches!(d, abi::Decl::Member(o) if callables::same_overload(o, m))
        });
    }
    let mut again = again.into_iter();
    items.retain(|_| !again.next().unwrap());
    let mut types = HashSet::new();
    let mut namespaces = HashSet::new();
    for d in items.iter() {
        match d {
            abi::Decl::Class(_) | abi::Decl::Enum(_) | abi::Decl::Alias(_) => {
                types.extend(d.name().map(String::from));
            }
            abi::Decl::Namespace(n) => {
                namespaces.insert(n.name.clone());
            }
            abi::Decl::Member(_) | abi::Decl::Module(_) => {}
        }
    }
    // The values that keep their names.
    let mut values = ts_gen_abi::naming::Used::default();
    for d in items.iter() {
        if let abi::Decl::Member(m) = d {
            values.extend(m.kind.name().filter(|n| !types.contains(*n)));
        }
    }
    let mut renamed: HashMap<String, String> = HashMap::new();
    for d in items.iter_mut() {
        match d {
            abi::Decl::Namespace(n) => name_values_apart(&mut n.items),
            abi::Decl::Module(m) => name_values_apart(&mut m.items),
            abi::Decl::Member(m) => {
                let Some(name) = m.kind.name().filter(|n| types.contains(*n)) else {
                    continue;
                };
                let to = renamed.entry(name.to_string()).or_insert_with(|| {
                    let to = names::unique(&names::value(name), |n| {
                        n == name
                            || types.contains(n)
                            || namespaces.contains(n)
                            || values.contains(n)
                    });
                    values.claim(&to);
                    to
                });
                callables::constant_getter(m);
                callables::rename_member(m, to);
            }
            _ => {}
        }
    }
}

/// A declaration's IR name and its JS name.
fn js_names(d: &abi::Decl) -> impl Iterator<Item = &str> {
    let js = d.meta().attrs.js.iter().find_map(|e| match e {
        abi::JsEntry::Name(n) => Some(n.as_str()),
        _ => None,
    });
    d.name().into_iter().chain(js)
}

/// Whether `d` is more than aliases, which are types alone: an export
/// names a declaration with a value.
fn has_value(d: &abi::Decl) -> bool {
    match d {
        abi::Decl::Alias(_) => false,
        abi::Decl::Namespace(n) => n.items.iter().any(has_value),
        _ => true,
    }
}

/// Whether something of `d` binds through a JS value of its module
/// (IR.md §5), which an export entry naming `d` then exports.
fn binds_value(d: &abi::Decl) -> bool {
    let through_value = |m: &abi::Member| {
        let js = &m.meta.attrs.js[..];
        let needs_none =
            abi::JsEntries::object(js).is_some() || abi::JsEntries::new_value(js).is_some();
        m.is_static || matches!(m.kind, abi::MemberKind::New(_)) && !needs_none
    };
    match d {
        abi::Decl::Member(_) => true,
        abi::Decl::Class(c) => {
            c.kind == abi::ClassKind::Class || c.members.iter().any(through_value)
        }
        abi::Decl::Enum(e) => !e.members.is_empty(),
        abi::Decl::Namespace(n) => n.items.iter().any(binds_value),
        abi::Decl::Alias(_) | abi::Decl::Module(_) => false,
    }
}

/// A module declaration no export reaches has no JS value (IR.md §5): a
/// class lowers as an interface, keeping only what works without the value.
fn type_only(items: &mut Vec<abi::Decl>, exports: &[abi::ExportName]) {
    let reached = |d: &abi::Decl| js_names(d).any(|n| exports.iter().any(|e| e.name == n));
    fn strip(d: &mut abi::Decl) -> bool {
        match d {
            abi::Decl::Class(c) => {
                c.kind = abi::ClassKind::Interface;
                c.extends.append(&mut c.implements);
                c.members.retain(|m| {
                    !m.is_static
                        && match m.kind {
                            abi::MemberKind::New(_) => {
                                abi::JsEntries::object(&m.meta.attrs.js[..]).is_some()
                                    || abi::JsEntries::new_value(&m.meta.attrs.js[..]).is_some()
                            }
                            _ => true,
                        }
                });
                true
            }
            abi::Decl::Namespace(n) => {
                n.items.retain_mut(strip);
                true
            }
            abi::Decl::Member(_) => false,
            abi::Decl::Enum(_) | abi::Decl::Module(_) | abi::Decl::Alias(_) => true,
        }
    }
    items.retain_mut(|d| reached(d) || strip(d));
}
