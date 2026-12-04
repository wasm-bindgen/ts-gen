//! Rust bindings from the ts-gen IR (`IR.md`).
//!
//! The IR the producer lowers is the generator's input. Declaration kinds
//! move over one at a time: a kind handled here is emitted from its IR
//! declaration, and every other kind still reads the parse.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};

use proc_macro2::TokenStream;
use quote::quote;
use ts_gen_abi::enums::{self, EnumRef, Shape};
use ts_gen_abi::ir as abi;
use ts_gen_abi::ir::JsEntries;
use ts_gen_abi::resolve::{Context, Location, Symbols, TypeDecl};

use super::{ir_callables, ir_types};
use ts_gen_model::context::TypeId;

/// The lowered IR, and where each parsed declaration is in it.
pub struct IrDecls {
    ir: abi::Ir,
    locations: HashMap<TypeId, Location>,
    ids: HashMap<Location, TypeId>,
    /// See [`ir_types::synthesised_names`].
    names: HashMap<Location, String>,
    /// What the lowering left out of the IR, and those of its warnings
    /// already repeated.
    unlowered: Vec<ts_gen::lower::Unlowered>,
    repeated: RefCell<HashSet<usize>>,
    /// Whether the bindings are per monomorphization.
    mono: bool,
    pub families: super::families::Families,
    /// The construct the last members read couldn't be stated for.
    why: RefCell<Option<String>>,
    stating: RefCell<Vec<Location>>,
    /// The types some parameter takes whole, by name.
    taken_whole: HashSet<String>,
}

impl IrDecls {
    /// The IR's declarations, then std's, which it resolves against.
    fn symbols(&self) -> Symbols<'_> {
        Symbols::with_libs(&self.ir, &[super::std_ir()])
    }

    /// `declares` says whether the model has a type of a name already.
    pub fn new(lowered: ts_gen::lower::Lowered, declares: &dyn Fn(&str) -> bool) -> Self {
        let ids = lowered
            .locations
            .iter()
            .map(|(id, loc)| (loc.clone(), *id))
            .collect();
        let names = ir_types::synthesised_names(
            &lowered.ir,
            &[super::std_ir()],
            &ids,
            &lowered.alias_enums,
            &lowered.numbered,
            declares,
        );
        let mut taken_whole = HashSet::new();
        taken(&lowered.ir.items, &mut taken_whole);
        IrDecls {
            taken_whole,
            ir: lowered.ir,
            locations: lowered.locations,
            ids,
            names,
            unlowered: lowered.unlowered,
            repeated: RefCell::default(),
            mono: false,
            families: Default::default(),
            why: RefCell::default(),
            stating: RefCell::default(),
        }
    }

    /// Whether a parameter of some callable takes a type named `name`
    /// whole, rather than as a `union` of its arms.
    pub fn taken_whole(&self, name: &str) -> bool {
        self.taken_whole.contains(name)
    }

    /// Read associated types per monomorphization, through the traits of
    /// their families.
    pub fn monomorphize(&mut self) {
        self.mono = true;
        self.families = super::families::Families::new(&self.ir);
    }

    /// The Rust type of the IR enum `t`, named at `at`: the parse's, or
    /// one of string literals the IR synthesised, under the IR's name.
    pub fn enum_type(
        &self,
        cgctx: &super::typemap::CodegenContext<'_>,
        t: &abi::Type,
        at: &Location,
        scope: ts_gen_model::scope::ScopeId,
        from_module: &ts_gen_model::ir::ModuleContext,
    ) -> Option<ts_gen_model::ir::TypeRef> {
        let abi::Type::Named(r) = t else {
            return None;
        };
        let segments = super::ir_types::ts_segments(&r.path);
        if cgctx
            .gctx
            .resolve_path(scope, &segments.join("."))
            .is_some()
        {
            return Some(ts_gen_model::ir::TypeRef::Reference {
                segments: segments.clone(),
                generic_args: Vec::new(),
            });
        }
        let symbols = self.symbols();
        let cx = ts_gen_abi::resolve::Context {
            module: at.module.as_deref(),
            namespace: at.path[..at.path.len().saturating_sub(1)]
                .iter()
                .map(String::as_str)
                .collect(),
            ..Default::default()
        };
        let (loc, TypeDecl::Enum(decl)) = symbols.resolve_decl(&r.path, &cx)? else {
            return None;
        };
        let name = match self.names.get(&loc) {
            Some(name) => name,
            None => segments.last()?,
        };
        let flat = enums::flatten(
            &symbols,
            EnumRef {
                loc: Some(loc),
                lib: symbols.lib_of(&r.path, &cx),
                decl,
            },
        )
        .ok()?;
        if flat.shape != Shape::Unit {
            return None;
        }
        let literals: Vec<ts_gen_model::ir::TypeRef> = flat
            .arms
            .iter()
            .map(|a| literal(a.arm).map(|l| ts_gen_model::ir::TypeRef::StringLiteral(l.into())))
            .collect::<Option<_>>()?;
        let name = cgctx.synthesise_literal_enum(name, &literals, true, scope, from_module)?;
        Some(ts_gen_model::ir::TypeRef::ident(name))
    }

    /// Each error class the throws enums of the IR's members match, first
    /// seen first: an IR class as its parse declaration, any other (a
    /// builtin, an `--external`) by name. An arm with no class, `err`'s
    /// fallback, matches `Error`.
    pub fn error_classes(&self) -> Vec<Result<TypeId, String>> {
        let symbols = self.symbols();
        let mut enums = Vec::new();
        throws_enums(&self.ir.items, None, &mut Vec::new(), &mut enums);
        let mut out = Vec::new();
        let mut seen = Vec::new();
        for (path, module, namespace) in enums {
            let cx = Context {
                module,
                namespace,
                ..Default::default()
            };
            let Some(e) = enums::resolve(&symbols, &path, &cx) else {
                continue;
            };
            if seen.contains(&(e.loc.clone(), e.decl.name.clone())) {
                continue;
            }
            seen.push((e.loc.clone(), e.decl.name.clone()));
            let Ok(flat) = enums::flatten(&symbols, e) else {
                continue;
            };
            for arm in &flat.arms {
                let class = arm.arm.meta.attrs.js.iter().find_map(|j| match j {
                    abi::JsEntry::Class(preds) => preds.first(),
                    _ => None,
                });
                let class = match class {
                    Some(pred) => {
                        let owner = arm.owner.loc.as_ref();
                        let cx = Context {
                            module: owner.and_then(|l| l.module.as_deref()),
                            namespace: owner
                                .map(|l| {
                                    l.path[..l.path.len() - 1]
                                        .iter()
                                        .map(String::as_str)
                                        .collect()
                                })
                                .unwrap_or_default(),
                            ..Default::default()
                        };
                        match symbols.resolve_decl(&pred.class, &cx) {
                            Some((loc, _)) if self.ids.contains_key(&loc) => Ok(self.ids[&loc]),
                            _ => Err(pred.class.segments.last().cloned().unwrap_or_default()),
                        }
                    }
                    None if arm.is_fallback() => Err("Error".to_string()),
                    None => continue,
                };
                if !out.contains(&class) {
                    out.push(class);
                }
            }
        }
        out
    }

    /// Where the parsed declaration `id` is in the IR.
    pub fn location(&self, id: TypeId) -> Option<&Location> {
        self.locations.get(&id)
    }

    /// The name of `id`'s constructor through the JS value at `value`
    /// (`@js(new = Wrap2) new wrap2(...)`), `None` when unnamed, if it
    /// has one.
    pub fn value_constructor(&self, id: TypeId, value: &str) -> Option<Option<&str>> {
        let loc = self.locations.get(&id)?;
        let (name, namespace) = loc.path.split_last()?;
        let class = self
            .container(loc.module.as_deref(), namespace)?
            .iter()
            .find_map(|d| match d {
                abi::Decl::Class(c) if &c.name == name => Some(c),
                _ => None,
            })?;
        class.members.iter().find_map(|m| match &m.kind {
            abi::MemberKind::New(n)
                if m.meta
                    .attrs
                    .js
                    .new_value()
                    .is_some_and(|p| p.segments.join(".") == value) =>
            {
                Some(n.as_deref())
            }
            _ => None,
        })
    }

    /// The items of the container at `module` and `namespace`.
    fn container(&self, module: Option<&str>, namespace: &[String]) -> Option<&[abi::Decl]> {
        let mut items: &[abi::Decl] = match module {
            None => &self.ir.items,
            Some(spec) => self.ir.items.iter().find_map(|d| match d {
                abi::Decl::Module(m) if m.spec == spec => Some(m.items.as_slice()),
                _ => None,
            })?,
        };
        for name in namespace {
            items = items.iter().find_map(|d| match d {
                abi::Decl::Namespace(n) if &n.name == name => Some(n.items.as_slice()),
                _ => None,
            })?;
        }
        Some(items)
    }

    /// Whether the declaration at `loc` is `public` in JS: named so, by its
    /// `@js(name)`, or exported as it.
    pub fn exports_as(&self, loc: &Location, public: &str) -> bool {
        let Some((local, namespace)) = loc.path.split_last() else {
            return false;
        };
        let module = loc.module.as_deref();
        let js = self.container(module, namespace).is_some_and(|items| {
            items.iter().any(|d| match d {
                abi::Decl::Class(c) if &c.name == local => c
                    .meta
                    .attrs
                    .js
                    .contains(&abi::JsEntry::Name(public.to_string())),
                _ => false,
            })
        });
        local == public || js || self.local(module, public) == local
    }

    /// The declaration `module` exports as `public`.
    fn local<'a>(&'a self, module: Option<&str>, public: &'a str) -> &'a str {
        let exports = self.ir.items.iter().find_map(|d| match d {
            abi::Decl::Module(m) if Some(m.spec.as_str()) == module => m.exports.as_ref(),
            _ => None,
        });
        exports
            .into_iter()
            .flatten()
            .find(|e| e.alias.as_deref().unwrap_or(&e.name) == public)
            .map_or(public, |e| &e.name)
    }

    /// `namespace` in the container `module`, borrowed from the IR.
    fn namespace(&self, module: Option<&str>, namespace: &[String]) -> Option<Vec<&str>> {
        let mut items = self.container(module, &[])?;
        let mut out = Vec::with_capacity(namespace.len());
        for name in namespace {
            let n = items.iter().find_map(|d| match d {
                abi::Decl::Namespace(n) if &n.name == name => Some(n),
                _ => None,
            })?;
            out.push(n.name.as_str());
            items = &n.items;
        }
        Some(out)
    }

    /// The overloads of the callable `js_name` at `site`, stated in the
    /// signature model. `None` when any can't be, for [`Self::why`], or
    /// the IR declares none.
    pub fn callable(
        &self,
        gctx: &ts_gen_model::context::GlobalContext,
        site: &ir_callables::Site<'_>,
        js_name: &str,
        scope: ts_gen_model::scope::ScopeId,
        bound: &[ts_gen_model::scope::ScopeId],
    ) -> Option<Vec<ir_types::Overload>> {
        self.members(gctx, site, js_name, scope, bound, |cx, members| {
            let overloads: Vec<_> = members
                .iter()
                .flat_map(|m| {
                    let omittable = omittable(&members, m);
                    let arms = expand((*m).clone(), Vec::new()).into_iter();
                    arms.map(move |(m, nulls)| (m, nulls, omittable.clone()))
                })
                .map(|(m, nulls, omittable)| ir_types::overload(cx, &m, &nulls, &omittable))
                .collect::<Option<_>>()?;
            (!overloads.is_empty()).then_some(overloads)
        })
    }

    /// The construct the members last read couldn't be stated for, if
    /// that is why they weren't.
    pub fn why(&self) -> Option<String> {
        self.why.borrow().clone()
    }

    /// The type of the accessor at `site`: what a getter reads, or what a
    /// setter writes. `None` when the setter writes more than one type.
    pub fn accessor(
        &self,
        gctx: &ts_gen_model::context::GlobalContext,
        site: &ir_callables::Site<'_>,
        js_name: &str,
        scope: ts_gen_model::scope::ScopeId,
    ) -> Option<ts_gen_model::ir::TypeRef> {
        match &self.accessors(gctx, site, js_name, scope)?.0[..] {
            [t] => Some(t.clone()),
            _ => None,
        }
    }

    /// What the getter `js_name` at `site` throws.
    pub fn getter_throws(
        &self,
        gctx: &ts_gen_model::context::GlobalContext,
        site: &ir_callables::Site<'_>,
        js_name: &str,
        scope: ts_gen_model::scope::ScopeId,
    ) -> Option<ts_gen_model::ir::Throws> {
        self.members(
            gctx,
            site,
            js_name,
            scope,
            &[],
            |cx, members| match &members[..] {
                [m] => Some(ir_types::getter_throws(cx, m)),
                _ => None,
            },
        )
    }

    /// The field `js_name` reads at `site`: whether its getter can read
    /// `undefined`, which leaves the field optional, and the getter's doc.
    pub fn field(
        &self,
        gctx: &ts_gen_model::context::GlobalContext,
        site: &ir_callables::Site<'_>,
        js_name: &str,
        scope: ts_gen_model::scope::ScopeId,
    ) -> Option<(bool, Option<String>)> {
        fn omittable(t: &abi::Type) -> bool {
            match t {
                abi::Type::Nullable(_, false) => true,
                abi::Type::Nullable(t, true) => omittable(t),
                _ => false,
            }
        }
        self.members(gctx, site, js_name, scope, &[], |_, members| {
            let [m] = &members[..] else {
                return None;
            };
            Some((omittable(&m.result), m.meta.doc.clone()))
        })
    }

    /// What each accessor `js_name` at `site` reads or writes: one per
    /// setter of a union the IR writes arm by arm. `None` when any can't be
    /// stated. With it, whether it's a parent's the child doesn't pass its
    /// parameters to, which the child reads as the parent declares it.
    pub fn accessors(
        &self,
        gctx: &ts_gen_model::context::GlobalContext,
        site: &ir_callables::Site<'_>,
        js_name: &str,
        scope: ts_gen_model::scope::ScopeId,
    ) -> Option<(Vec<ts_gen_model::ir::TypeRef>, bool)> {
        self.members(gctx, site, js_name, scope, &[], |cx, members| {
            let ts = null_arms(members)
                .iter()
                .map(|(m, _)| {
                    let bases = ir_types::bases(cx, m).into_iter().map(|(t, _)| t);
                    let read = std::iter::once(ir_types::accessor(cx, m)?);
                    Some(read.chain(bases).collect())
                })
                .collect::<Option<Vec<Vec<_>>>>()?
                .concat();
            if ts.is_empty() {
                return None;
            }
            Some((ts, !cx.erased.is_empty()))
        })
    }

    /// The literals of the named enums a setter of `js_name` at `site`
    /// takes as themselves.
    pub fn base_literals(
        &self,
        gctx: &ts_gen_model::context::GlobalContext,
        site: &ir_callables::Site<'_>,
        js_name: &str,
        scope: ts_gen_model::scope::ScopeId,
    ) -> Vec<ts_gen_model::ir::TypeRef> {
        let held = |cx: &ir_types::Cx<'_>, members: Vec<&abi::Member>| {
            let members = null_arms(members);
            let bases = members.iter().flat_map(|(m, _)| ir_types::bases(cx, m));
            Some(bases.flat_map(|(_, held)| held).collect())
        };
        self.members(gctx, site, js_name, scope, &[], held)
            .unwrap_or_default()
    }

    /// Whether the IR declares a member binding `js_name` at `site`.
    pub fn declares(
        &self,
        gctx: &ts_gen_model::context::GlobalContext,
        site: &ir_callables::Site<'_>,
        js_name: &str,
        scope: ts_gen_model::scope::ScopeId,
    ) -> bool {
        self.members(gctx, site, js_name, scope, &[], |_, members| {
            Some(!members.is_empty())
        })
        .unwrap_or(false)
    }

    /// The lowering's warnings for leaving `name` out of the IR at `site`,
    /// each given once; `None` when it reported none. `name` is the
    /// declaration's own, not one its module exports it as. A member a
    /// class inherits is its parent's.
    pub fn unlowered(&self, site: &ir_callables::Site<'_>, name: &str) -> Option<Vec<&str>> {
        use ir_callables::Form;
        // The path by its public name, then as written, as `members` reads it.
        [true, false].into_iter().find_map(|public| {
            let at = Location {
                module: site.module.map(Into::into),
                path: self.local_path(site, public),
            };
            match site.form {
                Form::Get | Form::Set | Form::Method => {
                    self.inherited_unlowered(&self.symbols(), &at, name, &mut Vec::new())
                }
                _ => self.unlowered_at(&at, Some(name)),
            }
        })
    }

    /// The lowering's warnings for what it left out of the declaration
    /// `id` that nothing binds by name, each given once.
    pub fn unnamed_unlowered(&self, id: TypeId) -> Vec<&str> {
        let at = self.locations.get(&id);
        at.and_then(|at| self.unlowered_at(at, None))
            .unwrap_or_default()
    }

    fn unlowered_at(&self, owner: &Location, name: Option<&str>) -> Option<Vec<&str>> {
        let found: Vec<(usize, &str)> = self
            .unlowered
            .iter()
            .enumerate()
            .filter(|(_, u)| u.owner == *owner && u.name.as_deref() == name)
            .map(|(i, u)| (i, u.message.as_str()))
            .collect();
        let mut repeated = self.repeated.borrow_mut();
        (!found.is_empty()).then(|| {
            let new = found.into_iter().filter(|(i, _)| repeated.insert(*i));
            new.map(|(_, message)| message).collect()
        })
    }

    /// [`Self::unlowered_at`] the class at `at`, else the nearest parent
    /// it was left out of.
    fn inherited_unlowered(
        &self,
        symbols: &Symbols<'_>,
        at: &Location,
        name: &str,
        seen: &mut Vec<Location>,
    ) -> Option<Vec<&str>> {
        if seen.contains(at) {
            return None;
        }
        seen.push(at.clone());
        if let Some(found) = self.unlowered_at(at, Some(name)) {
            return Some(found);
        }
        let (class, namespace) = at.path.split_last()?;
        let items = self.container(at.module.as_deref(), namespace)?;
        let class = items.iter().find_map(|d| match d {
            abi::Decl::Class(c) if &c.name == class => Some(c),
            _ => None,
        })?;
        class.extends.iter().find_map(|r| {
            let (parent, _) = symbols.resolve_decl(&r.path, &at.context())?;
            self.inherited_unlowered(symbols, &parent, name, seen)
        })
    }

    /// `site`'s path as the IR declares it: `public` reads its first name
    /// as one its module exports.
    fn local_path(&self, site: &ir_callables::Site<'_>, public: bool) -> Vec<String> {
        match site.path.split_first() {
            Some((first, rest)) if public => {
                std::iter::once(self.local(site.module, first).to_string())
                    .chain(rest.iter().cloned())
                    .collect()
            }
            _ => site.path.to_vec(),
        }
    }

    /// The members at `site` that bind `js_name` in its form.
    fn members<R>(
        &self,
        gctx: &ts_gen_model::context::GlobalContext,
        site: &ir_callables::Site<'_>,
        js_name: &str,
        scope: ts_gen_model::scope::ScopeId,
        bound: &[ts_gen_model::scope::ScopeId],
        f: impl Fn(&ir_types::Cx<'_>, Vec<&abi::Member>) -> Option<R>,
    ) -> Option<R> {
        // A module's export list binds its declarations to their public
        // names, which the site names them by, unless the module declares
        // one of that name too (`namespace M` beside `export { N as M }`).
        let mapped = std::iter::once(js_name)
            .chain(site.path.first().map(String::as_str))
            .any(|n| self.local(site.module, n) != n);
        self.why.replace(None);
        self.stating.borrow_mut().clear();
        self.members_at(gctx, site, js_name, scope, bound, true, &f)
            .or_else(|| {
                mapped
                    .then(|| self.members_at(gctx, site, js_name, scope, bound, false, &f))
                    .flatten()
            })
    }

    #[allow(clippy::too_many_arguments)]
    fn members_at<R>(
        &self,
        gctx: &ts_gen_model::context::GlobalContext,
        site: &ir_callables::Site<'_>,
        js_name: &str,
        scope: ts_gen_model::scope::ScopeId,
        bound: &[ts_gen_model::scope::ScopeId],
        public: bool,
        f: &impl Fn(&ir_types::Cx<'_>, Vec<&abi::Member>) -> Option<R>,
    ) -> Option<R> {
        use ir_callables::Form;
        let path = self.local_path(site, public);
        let js_name = match site.form {
            Form::Function | Form::Variable if path.is_empty() && public => {
                self.local(site.module, js_name)
            }
            _ => js_name,
        };
        let site = &ir_callables::Site {
            path: &path,
            ..*site
        };
        let form = |m: &abi::Member| match &m.kind {
            abi::MemberKind::Method(_) if m.is_static => Form::Static,
            abi::MemberKind::Method(_) => Form::Method,
            abi::MemberKind::Get(_) if m.is_static => Form::StaticGet,
            abi::MemberKind::Get(_) => Form::Get,
            abi::MemberKind::Set(_) if m.is_static => Form::StaticSet,
            abi::MemberKind::Set(_) => Form::Set,
            abi::MemberKind::New(_) if m.meta.attrs.js.new_value().is_some() => Form::Value,
            abi::MemberKind::New(_) => Form::Constructor,
        };
        let binds = |m: &&abi::Member| {
            let f = form(m);
            (f == site.form
                || site.form == Form::Function && f == Form::Method
                || site.form == Form::Variable && f == Form::Get)
                && match site.form {
                    Form::Constructor => true,
                    Form::Value => m
                        .meta
                        .attrs
                        .js
                        .new_value()
                        .is_some_and(|p| p.segments.last().is_some_and(|n| n == js_name)),
                    _ => ir_types::is_named(m, js_name),
                }
        };
        let symbols = self.symbols();
        let mut tparams: &[abi::TypeParam] = &[];
        let mut erased = Vec::new();
        let mut assoc: &[abi::Assoc] = &[];
        let mut module = site.module;
        let mut instance = Vec::new();
        let (namespace, members): (Vec<&str>, Vec<&abi::Member>) = match site.form {
            Form::Function | Form::Variable => {
                match self.container(site.module, site.path).map(|items| {
                    items
                        .iter()
                        .filter_map(|d| match d {
                            abi::Decl::Member(m) if !m.export => Some(m),
                            _ => None,
                        })
                        .filter(binds)
                        .collect::<Vec<_>>()
                }) {
                    Some(members) if !members.is_empty() || site.path.is_empty() => {
                        (site.path.iter().map(String::as_str).collect(), members)
                    }
                    // A namespace merged into a class or enum, whose functions
                    // are the declaration's static members (its namespace
                    // holding only its types, if any).
                    _ => {
                        let (name, namespace) = site.path.split_last()?;
                        let items = self.container(site.module, namespace)?;
                        let statics = items.iter().find_map(|d| match d {
                            abi::Decl::Class(c) if &c.name == name => Some(&c.members),
                            abi::Decl::Enum(e) if &e.name == name => Some(&e.members),
                            _ => None,
                        })?;
                        let of = match site.form {
                            Form::Function => Form::Static,
                            _ => Form::StaticGet,
                        };
                        let members = statics
                            .iter()
                            .filter(|m| form(m) == of && ir_types::is_named(m, js_name))
                            .collect();
                        (self.namespace(module, namespace)?, members)
                    }
                }
            }
            _ => {
                let (class, namespace) = site.path.split_last()?;
                let items = self.container(site.module, namespace)?;
                let class = items.iter().find_map(|d| match d {
                    abi::Decl::Class(c) if &c.name == class => Some(c),
                    _ => None,
                })?;
                let at = Location {
                    module: site.module.map(Into::into),
                    path: site.path.to_vec(),
                };
                // An instance member the class inherits from a parent
                // the parse flattens into it.
                let inherits = matches!(site.form, Form::Get | Form::Set | Form::Method);
                let (loc, class, passed, args) = match class.members.iter().any(|m| binds(&m))
                    || !inherits
                {
                    true => (at, class, true, Vec::new()),
                    // Without mono, through a parent passed literal-only
                    // arguments too.
                    false => inherited(&symbols, &at, class, &binds, !self.mono, &mut Vec::new())?,
                };
                tparams = &class.tparams;
                instance = args;
                if !passed && instance.is_empty() {
                    erased = tparams.iter().map(|p| p.name.as_str()).collect();
                }
                assoc = &class.assoc;
                module = loc.module.as_deref().and_then(|m| {
                    self.ir.items.iter().find_map(|d| match d {
                        abi::Decl::Module(x) if x.spec == m => Some(x.spec.as_str()),
                        _ => None,
                    })
                });
                let namespace = self.namespace(module, &loc.path[..loc.path.len() - 1])?;
                (namespace, class.members.iter().filter(binds).collect())
            }
        };
        let cx = ir_types::Cx {
            gctx,
            symbols: &symbols,
            ids: &self.ids,
            locations: &self.locations,
            names: &self.names,
            module,
            namespace,
            tparams: tparams.iter().map(|p| p.name.as_str()).collect(),
            assoc: assoc.iter().collect(),
            mono: self.mono,
            scope,
            erased,
            own: Vec::new(),
            bound,
            why: &self.why,
            stating: &self.stating,
        };
        if instance.is_empty() {
            return f(&cx, members);
        }
        // A parent's members at the concrete arguments the child passes.
        let arg = |n: &str| instance.iter().find(|(p, _)| p == n).map(|(_, a)| a);
        // An associated type (`PluralizeUnits`, or `Units.PluralizeUnits`),
        // at its parameter's argument's row.
        let row = |param: Option<&str>, name: &str| {
            let assoc = assoc
                .iter()
                .find(|x| x.name == name && param.is_none_or(|p| x.param == p))?;
            let a = arg(&assoc.param)?;
            assoc
                .rows
                .iter()
                .find(|(e, _)| e == a)
                .map(|(_, t)| t.clone())
        };
        let at = |t: &abi::Type| {
            t.map_named(&|r| match &r.path.segments[..] {
                [n] if r.args.is_empty() => arg(n).cloned().or_else(|| row(None, n)),
                [n, name] if r.args.is_empty() => row(Some(n), name),
                _ => None,
            })
        };
        let members: Vec<abi::Member> = members
            .into_iter()
            .map(|m| abi::Member {
                params: m
                    .params
                    .iter()
                    .map(|p| abi::Param {
                        ty: at(&p.ty),
                        ..p.clone()
                    })
                    .collect(),
                result: at(&m.result),
                ..m.clone()
            })
            .collect();
        f(&cx, members.iter().collect())
    }

    /// Whether the parameter `name` of the declaration `id` is a
    /// family's literal-only parameter, which an argument of literals
    /// instantiates at their enum.
    pub fn family_param(&self, id: TypeId, name: &str) -> bool {
        self.locations
            .get(&id)
            .and_then(|loc| self.families.bounded.get(loc))
            .is_some_and(|b| b.param == name)
    }

    /// The enum `id` lowered to, with its hierarchy flattened.
    fn with_enum<R>(&self, id: TypeId, f: impl FnOnce(&enums::Flat<'_>) -> R) -> Option<R> {
        let loc = self.locations.get(&id)?;
        let symbols = self.symbols();
        let path = abi::Path::new(loc.path.clone());
        let cx = ts_gen_abi::resolve::Context {
            module: loc.module.as_deref(),
            namespace: Vec::new(),
            tparams: Vec::new(),
            ..Default::default()
        };
        let (loc, decl) = symbols.resolve_decl(&path, &cx)?;
        let TypeDecl::Enum(decl) = decl else {
            return None;
        };
        let flat = enums::flatten(
            &symbols,
            EnumRef {
                loc: Some(loc),
                lib: symbols.lib_of(&path, &cx),
                decl,
            },
        )
        .ok()?;
        Some(f(&flat))
    }

    /// The string or numeric enum `id` lowered to, as a wasm-bindgen enum
    /// named `name`. `None` when it isn't a unit enum, which the parse
    /// still emits.
    pub fn unit_enum(
        &self,
        id: TypeId,
        name: &str,
        js_namespace: &[String],
    ) -> Option<TokenStream> {
        self.with_enum(id, |flat| match flat.shape {
            Shape::Unit => Some(string_enum(flat, name)),
            Shape::Carrier(_) => Some(numeric_enum(flat, name, js_namespace)),
            Shape::Payload => None,
        })
        .flatten()
    }
}

/// The JS literal of a string enum arm.
fn literal(arm: &abi::Arm) -> Option<&str> {
    arm.meta.attrs.js.iter().find_map(|e| match e {
        abi::JsEntry::Literal(s) => Some(s.as_str()),
        _ => None,
    })
}

fn alias_consts(name: &syn::Ident, flat: &enums::Flat<'_>, docs: bool) -> TokenStream {
    let consts: Vec<_> = flat
        .aliases
        .iter()
        .map(|(alias, target)| {
            let doc = if docs {
                super::doc_tokens(&alias.meta.doc)
            } else {
                quote! {}
            };
            let alias = super::typemap::make_ident(&alias.name);
            let target = super::typemap::make_ident(&flat.arms[*target].arm.name);
            quote! {
                #doc
                #[allow(non_upper_case_globals)]
                pub const #alias: #name = #name::#target;
            }
        })
        .collect();
    if consts.is_empty() {
        return quote! {};
    }
    quote! {
        impl #name {
            #(#consts)*
        }
    }
}

/// A string enum: each variant's discriminant is its JS literal. wasm-bindgen
/// never names one in JS, so it takes no `js_namespace`.
fn string_enum(flat: &enums::Flat<'_>, name: &str) -> TokenStream {
    let ident = super::typemap::make_ident(name);
    let derives = super::enums::enum_derives(false);
    let variants = flat.arms.iter().filter_map(|a| {
        let variant = super::typemap::make_ident(&a.arm.name);
        let value = literal(a.arm)?;
        Some(quote! { #variant = #value })
    });
    let aliases = alias_consts(&ident, flat, false);
    quote! {
        #[wasm_bindgen(private)]
        #derives
        pub enum #ident {
            #(#variants,)*
        }
        #aliases
    }
}

/// A numeric enum, `repr(u32)` unless a value is negative. wasm-bindgen
/// defines a JS object for it, placed by its `js_namespace`.
fn numeric_enum(flat: &enums::Flat<'_>, name: &str, js_namespace: &[String]) -> TokenStream {
    let ident = super::typemap::make_ident(name);
    let derives = super::enums::enum_derives(false);
    let js_namespace = super::js_namespace_attr(js_namespace).map(|ns| quote! { , #ns });
    let negative = flat.arms.iter().any(|a| a.value < 0);
    let repr = if negative {
        quote! { i32 }
    } else {
        quote! { u32 }
    };
    let variants = flat.arms.iter().map(|a| {
        let variant = super::typemap::make_ident(&a.arm.name);
        let doc = super::doc_tokens(&a.arm.meta.doc);
        let value = if negative {
            let v = a.value as i32;
            quote! { #v }
        } else {
            let v = a.value as u32;
            quote! { #v }
        };
        quote! {
            #doc
            #variant = #value
        }
    });
    let aliases = alias_consts(&ident, flat, true);
    quote! {
        #[wasm_bindgen(private #js_namespace)]
        #derives
        #[repr(#repr)]
        pub enum #ident {
            #(#variants,)*
        }
        #aliases
    }
}

/// Each enum a member throws or a future rejects with, and the container
/// naming it.
fn throws_enums<'a>(
    items: &'a [abi::Decl],
    module: Option<&'a str>,
    namespace: &mut Vec<&'a str>,
    out: &mut Vec<(abi::Path, Option<&'a str>, Vec<&'a str>)>,
) {
    fn futures(t: &abi::Type, out: &mut Vec<abi::Path>) {
        match t {
            abi::Type::Future(t, e) => {
                out.push(e.clone());
                futures(t, out);
            }
            abi::Type::Array(t) | abi::Type::Nullable(t, _) => futures(t, out),
            abi::Type::Tuple(ts) | abi::Type::TupleBox(ts) => {
                ts.iter().for_each(|t| futures(t, out))
            }
            abi::Type::Named(r) => r.args.iter().for_each(|t| futures(t, out)),
            _ => {}
        }
    }
    let member = |m: &abi::Member, namespace: &[&'a str], out: &mut Vec<_>| {
        let mut paths: Vec<abi::Path> = m.throws.iter().cloned().collect();
        futures(&m.result, &mut paths);
        out.extend(paths.into_iter().map(|p| (p, module, namespace.to_vec())));
    };
    for d in items {
        match d {
            abi::Decl::Member(m) => member(m, namespace, out),
            abi::Decl::Class(c) => c.members.iter().for_each(|m| member(m, namespace, out)),
            abi::Decl::Namespace(n) => {
                namespace.push(&n.name);
                throws_enums(&n.items, module, namespace, out);
                namespace.pop();
            }
            abi::Decl::Module(m) => throws_enums(&m.items, Some(&m.spec), &mut Vec::new(), out),
            _ => {}
        }
    }
}

/// The parent declaring a member, whether the child passes it its own
/// parameters, and the concrete arguments it passes instead.
type Parent<'a> = (Location, &'a abi::Class, bool, Vec<(String, abi::Type)>);

/// The parent of `class` (at `at`), or its parent in turn, declaring a
/// member `binds` accepts, and whether each parent on the way passes its
/// child's parameters on unchanged. Only one that does, or one with none,
/// reads alike from the child, unless `any`; a parent passed concrete
/// arguments, or one it passes them on to, reads at them.
fn inherited<'a>(
    symbols: &Symbols<'a>,
    at: &Location,
    class: &'a abi::Class,
    binds: &impl Fn(&&abi::Member) -> bool,
    any: bool,
    seen: &mut Vec<Location>,
) -> Option<Parent<'a>> {
    if seen.contains(at) {
        return None;
    }
    seen.push(at.clone());
    let cx = Context {
        module: at.module.as_deref(),
        namespace: at.path[..at.path.len() - 1]
            .iter()
            .map(String::as_str)
            .collect(),
        ..Default::default()
    };
    for r in &class.extends {
        let Some((loc, TypeDecl::Class(parent))) = symbols.resolve_decl(&r.path, &cx) else {
            continue;
        };
        let passed = r.args.len() == parent.tparams.len()
            && r.args.iter().zip(&parent.tparams).all(|(a, p)| {
                matches!(a, abi::Type::Named(n) if n.args.is_empty() && n.path.segments == [p.name.clone()])
            });
        // A literal-only parameter reads at its bound, alike at any argument.
        let literal = parent.tparams.iter().zip(&r.args).all(|(p, a)| {
            matches!(p.bound, Some(abi::Bound::In(_)))
                || matches!(a, abi::Type::Named(n) if n.args.is_empty() && n.path.segments == [p.name.clone()])
        });
        // Concrete arguments, which the parent's members read at
        // (`extends Box<string>`).
        let mentions_own = |t: &abi::Type| {
            let mut found = false;
            t.walk(&mut |t| {
                found |= matches!(t, abi::Type::Named(n) if n.args.is_empty()
                    && class.tparams.iter().any(|p| n.path.segments == [p.name.clone()]));
            });
            found
        };
        // Without mono, a literal family reads through its associated
        // types instead; with it, at the argument's rows.
        let family = !parent.assoc.is_empty()
            || parent
                .tparams
                .iter()
                .any(|p| matches!(p.bound, Some(abi::Bound::In(_))));
        let concrete = !passed
            && r.args.len() == parent.tparams.len()
            && !r.args.iter().any(mentions_own)
            && (!family || !any);
        if !passed && !(any && literal) && !concrete {
            continue;
        }
        let args: Vec<(String, abi::Type)> = match concrete && !(any && literal) {
            true => parent
                .tparams
                .iter()
                .map(|p| p.name.clone())
                .zip(r.args.iter().cloned())
                .collect(),
            false => Vec::new(),
        };
        if parent.members.iter().any(|m| binds(&m)) {
            return Some((loc, parent, passed, args));
        }
        match inherited(symbols, &loc, parent, binds, any, seen) {
            Some((loc, class, further, deeper)) if args.is_empty() => {
                return Some((loc, class, passed && further, deeper));
            }
            // Through parents passing the parameters on, whose names the
            // arguments keep.
            Some((loc, class, true, deeper)) if deeper.is_empty() => {
                return Some((loc, class, false, args));
            }
            _ => {}
        }
    }
    None
}

/// The names of the types the callables of `items` take whole.
fn taken(items: &[abi::Decl], out: &mut HashSet<String>) {
    fn member(m: &abi::Member, out: &mut HashSet<String>) {
        if matches!(m.kind, abi::MemberKind::Get(_) | abi::MemberKind::Set(_)) {
            return;
        }
        for p in m.params.iter().filter(|p| !p.union) {
            let mut t = &p.ty;
            while let abi::Type::Nullable(inner, _) = t {
                t = inner;
            }
            if let abi::Type::Named(r) = t {
                out.extend(r.path.segments.last().cloned());
            }
        }
    }
    for d in items {
        match d {
            abi::Decl::Member(m) => member(m, out),
            abi::Decl::Class(c) => c.members.iter().for_each(|m| member(m, out)),
            abi::Decl::Namespace(n) => taken(&n.items, out),
            abi::Decl::Module(m) => taken(&m.items, out),
            abi::Decl::Enum(_) | abi::Decl::Alias(_) => {}
        }
    }
}

/// The parameters of `m` a call can leave out: those a shorter overload of
/// `members` stops before.
fn omittable(members: &[&abi::Member], m: &abi::Member) -> Vec<String> {
    let names = |m: &abi::Member| m.params.iter().map(|p| p.name.clone()).collect::<Vec<_>>();
    let own = names(m);
    let shortest = members
        .iter()
        .map(|n| names(n))
        .filter(|n| n.len() < own.len() && own.starts_with(n))
        .map(|n| n.len())
        .min();
    shortest.map_or(Vec::new(), |at| own[at..].to_vec())
}

/// Rust's bindings of `members`: each `T!` parameter or
/// setter value is a value overload beside a constant `null` one (`f(x)`
/// and `f_with_null()`), and a `T?!` one omittable as well (`f()`,
/// `f_with_x(x)`, `f_with_null()`). With each, the parameters a `null`
/// stands for, by its place in `@js(args)`.
fn null_arms(members: Vec<&abi::Member>) -> Vec<(abi::Member, Vec<(usize, String)>)> {
    members
        .into_iter()
        .flat_map(|m| expand(m.clone(), Vec::new()))
        .collect()
}

fn expand(m: abi::Member, nulls: Vec<(usize, String)>) -> Vec<(abi::Member, Vec<(usize, String)>)> {
    if m.export {
        return vec![(m, nulls)];
    }
    let last = m.params.len().saturating_sub(1);
    let Some((i, value)) = m.params.iter().enumerate().find_map(|(i, p)| match &p.ty {
        abi::Type::Nullable(t, true) => match &**t {
            // A trailing `T?!` is omitted in place of its `undefined`.
            abi::Type::Nullable(v, _) if i == last => Some((i, (**v).clone())),
            t => Some((i, t.clone())),
        },
        _ => None,
    }) else {
        return vec![(m, nulls)];
    };
    let mut with_value = m.clone();

    with_value.params[i].ty = value;
    let mut null = m;
    let name = null.params.remove(i).name;
    let template = null.meta.attrs.js.iter_mut().find_map(|e| match e {
        abi::JsEntry::Args(t) => Some(t),
        _ => None,
    });
    let lit = abi::Telem::Lit(abi::Literal::Null);
    let mut null_nulls = nulls.clone();
    match template {
        Some(t) => {
            for (at, e) in t.iter_mut().enumerate() {
                if matches!(e, abi::Telem::Param(n) if *n == name) {
                    *e = lit.clone();
                    null_nulls.push((at, name.clone()));
                }
            }
        }
        None => {
            let args = with_value
                .params
                .iter()
                .enumerate()
                .map(|(at, p)| match p.name == name {
                    true => {
                        null_nulls.push((at, name.clone()));
                        lit.clone()
                    }
                    false => abi::Telem::Param(p.name.clone()),
                })
                .collect();
            null.meta.attrs.js.push(abi::JsEntry::Args(args));
        }
    }
    let renamed = null
        .meta
        .attrs
        .js
        .iter()
        .any(|e| matches!(e, abi::JsEntry::Name(_)));
    if let abi::MemberKind::Set(n) = &mut null.kind {
        if !renamed {
            null.meta.attrs.js.insert(0, abi::JsEntry::Name(n.clone()));
        }
        n.push_str("WithNull");
    }
    let mut out = expand(with_value, nulls);
    out.extend(expand(null, null_nulls));
    out
}
