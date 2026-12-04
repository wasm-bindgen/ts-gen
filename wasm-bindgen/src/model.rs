//! The generator's model, built from the IR's declarations.
//!
//! The emitters read a [`Module`] and [`GlobalContext`]: declarations in
//! scopes, their heads, and their members as the sites the IR's members
//! bind at. [`build`] states those from an IR and its `with` libs alone.

use std::collections::{HashMap, HashSet};

use ts_gen_abi::enums::{self, EnumRef, Shape};
use ts_gen_abi::ir as abi;
use ts_gen_abi::ir::JsEntries;
use ts_gen_abi::resolve::{Context, Location, Symbols, Target, TypeDecl};
use ts_gen_model::context::{GlobalContext, TypeId};
use ts_gen_model::ir as pm;
use ts_gen_model::ir::{Module, ModuleContext, TypeDeclaration, TypeKind, TypeRef};
use ts_gen_model::scope::ScopeId;

use super::ir_types;

/// A model, and where each of its declarations is in the IR.
pub struct Model {
    pub module: Module,
    pub gctx: GlobalContext,
    pub locations: HashMap<TypeId, Location>,
}

/// The path the IR's globals are exported as, for [`super::ExportSpec::File`].
pub const GLOBALS: &str = "<ir>";

/// Where declarations are being read: a module block or the globals, and
/// the namespaces inside it.
#[derive(Clone)]
struct Place {
    module: Option<String>,
    ns: Vec<String>,
    /// The scope its names bind in, and the key of its exports.
    scope: ScopeId,
    exports: ScopeId,
}

impl Place {
    fn context(&self) -> ModuleContext {
        match &self.module {
            Some(m) => ModuleContext::Module(m.as_str().into()),
            None => ModuleContext::Global,
        }
    }

    fn loc(&self, name: &str) -> Location {
        let mut path = self.ns.clone();
        path.push(name.to_string());
        Location {
            module: self.module.clone(),
            path,
        }
    }
}

enum Pending<'a> {
    Class(&'a abi::Class),
    Alias(&'a abi::Alias),
    Enum(&'a abi::Enum),
    Union(&'a abi::Enum),
    Constructs(Vec<(&'a abi::Class, &'a abi::Member)>),
    Function(Vec<&'a abi::Member>),
    Variable(&'a abi::Member, bool),
}

struct Slot<'a> {
    id: TypeId,
    place: Place,
    body: ScopeId,
    pending: Pending<'a>,
}

struct Builder<'a> {
    symbols: Symbols<'a>,
    own: Symbols<'a>,
    gctx: GlobalContext,
    locations: HashMap<TypeId, Location>,
    ids: HashMap<Location, TypeId>,
    slots: Vec<Slot<'a>>,
    /// The enums being read as their arms.
    reading: std::cell::RefCell<Vec<Location>>,
    /// The classes the producer declared for lib types the input names.
    stubs: HashSet<*const abi::Class>,
    /// The scope every `module` block's is a child of.
    file: ScopeId,
    /// Names bound in a module for declarations of another, as an import
    /// binds them.
    imports: std::cell::RefCell<Vec<(ScopeId, String, TypeId)>>,
    /// The enums with payloads to declare, as a union alias is: those a
    /// parameter takes whole. Which of the IR's enums the producer invented
    /// is not in the IR.
    unions: HashSet<Location>,
}

/// Build the model of `ir`, which resolves against `libs`.
pub fn build(ir: &abi::Ir, libs: &[&abi::Ir], lib_name: Option<&str>) -> Model {
    let mut gctx = GlobalContext::new();
    let mut module = Module::new(&mut gctx, lib_name);
    let file = gctx.create_child_scope(module.global_scope);
    module.file_scopes.push(file);
    module.file_roots.push((
        GLOBALS.into(),
        pm::Root {
            exports: file,
            bindings: module.global_scope,
        },
    ));
    let mut b = Builder {
        symbols: Symbols::with_libs(ir, libs),
        own: Symbols::new(ir),
        gctx,
        locations: HashMap::new(),
        ids: HashMap::new(),
        slots: Vec::new(),
        reading: Default::default(),
        stubs: stubs(&ir.items),
        file,
        imports: Default::default(),
        unions: HashSet::new(),
    };
    let mut taken = HashSet::new();
    taken_whole(&ir.items, &Context::default(), &b.symbols, &mut taken);
    b.unions = taken;
    let globals = Place {
        module: None,
        ns: Vec::new(),
        scope: module.global_scope,
        exports: file,
    };
    // Each run of globals and each `module` block, in the IR's order.
    let mut values = HashMap::new();
    let mut at = 0;
    while at < ir.items.len() {
        if let abi::Decl::Module(m) = &ir.items[at] {
            let scope = b.gctx.create_child_scope(file);
            b.gctx
                .ambient_module_scopes
                .entry(m.spec.clone())
                .or_default()
                .push(scope);
            let root = pm::Root {
                exports: scope,
                bindings: scope,
            };
            module.module_roots.push((m.spec.clone(), root));
            let place = Place {
                module: Some(m.spec.clone()),
                ns: Vec::new(),
                scope,
                exports: scope,
            };
            let ids = b.declare(&m.items, &place, m.exports.as_deref(), &mut HashMap::new());
            module.types.extend(ids);
            at += 1;
            continue;
        }
        let run = ir.items[at..]
            .iter()
            .take_while(|d| !matches!(d, abi::Decl::Module(_)))
            .count();
        let ids = b.declare(&ir.items[at..at + run], &globals, None, &mut values);
        module.types.extend(ids);
        at += run;
    }
    b.bind_params();
    b.fill();
    for (scope, name, id) in b.imports.take() {
        b.gctx.scopes.insert(scope, name, id);
    }
    Model {
        module,
        gctx: b.gctx,
        locations: b.locations,
    }
}

/// The enums a parameter takes whole, rather than per arm.
fn taken_whole<'a>(
    items: &'a [abi::Decl],
    cx: &Context<'a>,
    symbols: &Symbols<'_>,
    out: &mut HashSet<Location>,
) {
    for d in items {
        match d {
            abi::Decl::Class(c) => {
                let cx = cx.with_class(c);
                for m in &c.members {
                    taken_by(m, &cx, symbols, out);
                }
            }
            abi::Decl::Member(m) => taken_by(m, cx, symbols, out),
            abi::Decl::Namespace(n) => {
                let mut inner = cx.clone();
                inner.namespace.push(&n.name);
                taken_whole(&n.items, &inner, symbols, out);
            }
            abi::Decl::Module(m) => {
                let inner = Context {
                    module: Some(&m.spec),
                    ..Context::default()
                };
                taken_whole(&m.items, &inner, symbols, out);
            }
            _ => {}
        }
    }
}

fn taken_by<'a>(
    m: &'a abi::Member,
    cx: &Context<'a>,
    symbols: &Symbols<'_>,
    out: &mut HashSet<Location>,
) {
    let cx = cx.with_tparams(&m.tparams);
    for p in m.params.iter().filter(|p| !p.union) {
        p.ty.walk(&mut |t| {
            let abi::Type::Named(r) = t else {
                return;
            };
            if let Some(Target::Decl(loc, TypeDecl::Enum(_))) = symbols.resolve(&r.path, &cx) {
                out.insert(loc.clone());
            }
        });
    }
}

/// The trailing memberless classes of the top level: the producer declares
/// one for each lib type the input names and no lib declares.
fn stubs(items: &[abi::Decl]) -> HashSet<*const abi::Class> {
    let bare = |c: &abi::Class| {
        c.members.is_empty()
            && c.extends.is_empty()
            && c.assoc.is_empty()
            && c.meta.doc.is_none()
            && c.meta.attrs == abi::Attrs::default()
            && !c.export
    };
    items
        .iter()
        .rev()
        .map_while(|d| match d {
            abi::Decl::Class(c) if bare(c) => Some(c as *const abi::Class),
            _ => None,
        })
        .collect()
}

/// An interface of `@js(index)` access alone, which the model reads as a
/// `Record`.
fn index_only(c: &abi::Class) -> bool {
    !c.members.is_empty()
        && c.extends.is_empty()
        && c.members
            .iter()
            .all(|m| m.meta.attrs.js.contains(&abi::JsEntry::Index))
}

fn js_name_of<'a>(meta: &'a abi::Meta, name: &'a str) -> &'a str {
    meta.attrs.js.rename().unwrap_or(name)
}

fn object_new(m: &abi::Member) -> bool {
    matches!(m.kind, abi::MemberKind::New(_)) && m.meta.attrs.js.contains(&abi::JsEntry::Object)
}

impl<'a> Builder<'a> {
    fn placeholder(&mut self, name: &str, place: &Place, doc: &Option<String>) -> TypeId {
        self.gctx.insert_type(TypeDeclaration {
            kind: TypeKind::Namespace(pm::NamespaceDecl {
                name: name.to_string(),
                declarations: Vec::new(),
                child_scope: place.scope,
            }),
            module_context: place.context(),
            doc: doc.clone(),
            scope_id: place.scope,
        })
    }

    /// Bind `name` as the type `id` of `place`, exported as itself unless
    /// the export list names it otherwise.
    fn bind(&mut self, place: &Place, name: &str, id: TypeId, exports: Option<&[abi::ExportName]>) {
        self.gctx.scopes.insert(place.scope, name.to_string(), id);
        self.gctx.declare(place.scope, name, id);
        self.export(place, name, exports, true);
    }

    fn export(
        &mut self,
        place: &Place,
        name: &str,
        exports: Option<&[abi::ExportName]>,
        type_only: bool,
    ) {
        let listed: Vec<&abi::ExportName> = exports
            .into_iter()
            .flatten()
            .filter(|e| e.name == name)
            .collect();
        for e in &listed {
            let public = e.alias.as_deref().unwrap_or(&e.name);
            self.gctx.exports.insert(place.exports, public, name);
        }
        // A list names values alone: a type is exported as itself.
        if listed.is_empty() && (exports.is_none() || type_only) {
            self.gctx.exports.insert(place.exports, name, name);
        }
    }

    fn shape(&self, loc: &Location, decl: &'a abi::Enum) -> Option<Shape> {
        let flat = enums::flatten(
            &self.symbols,
            EnumRef {
                loc: Some(loc.clone()),
                lib: None,
                decl,
            },
        )
        .ok()?;
        Some(flat.shape)
    }

    /// Declare `items` in `place`, giving their ids in order.
    fn declare(
        &mut self,
        items: &'a [abi::Decl],
        place: &Place,
        exports: Option<&[abi::ExportName]>,
        values: &mut HashMap<String, usize>,
    ) -> Vec<TypeId> {
        let mut out = Vec::new();
        for d in items {
            match d {
                abi::Decl::Module(_) => {}
                abi::Decl::Class(c) => {
                    if self.stubs.contains(&(c as *const _)) && place.module.is_none() {
                        continue;
                    }
                    if place.module.is_none()
                        && place.ns.is_empty()
                        && matches!(c.name.as_str(), "Record" | "NumberRecord")
                        && index_only(c)
                    {
                        continue;
                    }
                    let name = js_name_of(&c.meta, &c.name);
                    let id = self.placeholder(name, place, &c.meta.doc);
                    let has_value = c.kind == abi::ClassKind::Class;
                    self.gctx.scopes.insert(place.scope, name.to_string(), id);
                    self.gctx.declare(place.scope, name, id);
                    self.export(place, name, exports, !has_value);
                    let body = self.gctx.create_child_scope(place.scope);
                    self.slot(id, place, &c.name, body, Pending::Class(c));
                    out.push(id);
                    for m in &c.members {
                        let Some(path) = m.meta.attrs.js.new_value() else {
                            continue;
                        };
                        let [value] = &path.segments[..] else {
                            continue;
                        };
                        if path.base != abi::Base::Lexical {
                            continue;
                        }
                        let key = format!("var {value}");
                        if let Some(&at) = values.get(&key) {
                            if let Pending::Constructs(cs) = &mut self.slots[at].pending {
                                cs.push((c, m));
                            }
                            continue;
                        }
                        let id = self.placeholder(value, place, &None);
                        self.gctx.declare(place.scope, value, id);
                        self.export(place, value, exports, false);
                        let body = self.gctx.create_child_scope(place.scope);
                        values.insert(key, self.slots.len());
                        self.slots.push(Slot {
                            id,
                            place: place.clone(),
                            body,
                            pending: Pending::Constructs(vec![(c, m)]),
                        });
                        out.push(id);
                    }
                }
                abi::Decl::Alias(a) => {
                    let name = js_name_of(&a.meta, &a.name);
                    let id = self.placeholder(name, place, &a.meta.doc);
                    self.bind(place, name, id, exports);
                    let body = self.gctx.create_child_scope(place.scope);
                    self.slot(id, place, &a.name, body, Pending::Alias(a));
                    out.push(id);
                }
                abi::Decl::Enum(e) => {
                    let loc = place.loc(&e.name);
                    let unit = matches!(self.shape(&loc, e), Some(Shape::Unit | Shape::Carrier(_)));
                    if !unit && !self.unions.contains(&loc) {
                        continue;
                    }
                    let name = js_name_of(&e.meta, &e.name);
                    let id = self.placeholder(name, place, &e.meta.doc);
                    self.bind(place, name, id, exports);
                    let pending = match unit {
                        true => Pending::Enum(e),
                        false => Pending::Union(e),
                    };
                    self.slot(id, place, &e.name, place.scope, pending);
                    out.push(id);
                }
                abi::Decl::Namespace(n) => {
                    let name = js_name_of(&n.meta, &n.name);
                    let child = match self.gctx.scopes.get(place.scope).namespace(name) {
                        Some(child) => child,
                        None => self.gctx.create_child_scope(place.scope),
                    };
                    self.gctx
                        .scopes
                        .insert_namespace(place.scope, name.to_string(), child);
                    let mut ns = place.ns.clone();
                    ns.push(n.name.clone());
                    let inner = Place {
                        module: place.module.clone(),
                        ns,
                        scope: child,
                        exports: child,
                    };
                    let declarations = self.declare(&n.items, &inner, None, &mut HashMap::new());
                    let id = self.gctx.insert_type(TypeDeclaration {
                        kind: TypeKind::Namespace(pm::NamespaceDecl {
                            name: name.to_string(),
                            declarations,
                            child_scope: child,
                        }),
                        module_context: place.context(),
                        doc: n.meta.doc.clone(),
                        scope_id: place.scope,
                    });
                    self.gctx.declare(place.scope, name, id);
                    self.export(place, name, exports, true);
                    out.push(id);
                }
                abi::Decl::Member(m) if m.export => {}
                abi::Decl::Member(m) => {
                    let Some(name) = ir_types::js_name(m) else {
                        continue;
                    };
                    let (key, pending) = match &m.kind {
                        abi::MemberKind::Method(_) => (format!("fn {name}"), None),
                        abi::MemberKind::Get(_) => (format!("var {name}"), Some(false)),
                        abi::MemberKind::Set(_) => (format!("var {name}"), Some(true)),
                        abi::MemberKind::New(_) => continue,
                    };
                    if let Some(&at) = values.get(&key) {
                        match (&mut self.slots[at].pending, pending) {
                            (Pending::Function(ms), None) => ms.push(m),
                            (Pending::Variable(_, written), Some(true)) => *written = true,
                            _ => {}
                        }
                        continue;
                    }
                    let id = self.placeholder(name, place, &m.meta.doc);
                    self.gctx.declare(place.scope, name, id);
                    self.export(place, name, exports, false);
                    let body = self.gctx.create_child_scope(place.scope);
                    values.insert(key, self.slots.len());
                    let pending = match pending {
                        None => Pending::Function(vec![m]),
                        Some(written) => Pending::Variable(m, written),
                    };
                    self.slots.push(Slot {
                        id,
                        place: place.clone(),
                        body,
                        pending,
                    });
                    out.push(id);
                }
            }
        }
        out
    }

    fn slot(&mut self, id: TypeId, place: &Place, ir_name: &str, body: ScopeId, p: Pending<'a>) {
        let loc = place.loc(ir_name);
        self.locations.insert(id, loc.clone());
        self.ids.insert(loc, id);
        self.slots.push(Slot {
            id,
            place: place.clone(),
            body,
            pending: p,
        });
    }

    fn cx<'s>(&self, place: &'s Place) -> Context<'s> {
        Context {
            module: place.module.as_deref(),
            namespace: place.ns.iter().map(String::as_str).collect(),
            ..Context::default()
        }
    }

    /// Bind each declaration's type parameters in its body, erasing those
    /// of literals alone as the parse does.
    fn bind_params(&mut self) {
        for i in 0..self.slots.len() {
            let slot = &self.slots[i];
            let (tparams, body) = match &slot.pending {
                Pending::Class(c) => (&c.tparams, slot.body),
                Pending::Alias(a) => (&a.tparams, slot.body),
                _ => continue,
            };
            let place = slot.place.clone();
            let cx = self.cx(&place).with_tparams(tparams);
            let mut params = self.type_params(tparams, &cx, body);
            self.gctx
                .scopes
                .bind_type_params_keeping(body, &mut params, |_| true);
        }
    }

    fn type_params(
        &self,
        tparams: &[abi::TypeParam],
        cx: &Context<'_>,
        scope: ScopeId,
    ) -> Vec<pm::TypeParam> {
        tparams
            .iter()
            .map(|p| pm::TypeParam {
                name: p.name.clone(),
                constraint: match &p.bound {
                    Some(abi::Bound::Subtype(t)) => Some(self.raise(t, cx, scope)),
                    Some(abi::Bound::In(ts)) => {
                        Some(TypeRef::union(ts.iter().map(|t| self.raise(t, cx, scope))))
                    }
                    Some(abi::Bound::KeyOf(t)) => {
                        Some(TypeRef::KeyOf(Box::new(self.raise(t, cx, scope))))
                    }
                    None => None,
                },
                default: p.default.as_ref().map(|t| self.raise(t, cx, scope)),
            })
            .collect()
    }

    /// A declaration's type parameters, less those its body erased.
    fn kept_params(
        &mut self,
        tparams: &[abi::TypeParam],
        cx: &Context<'_>,
        body: ScopeId,
    ) -> Vec<pm::TypeParam> {
        let erased = self.gctx.scopes.erased_positions(body).to_vec();
        let params = self.type_params(tparams, cx, body);
        params
            .into_iter()
            .enumerate()
            .filter(|(i, _)| !erased.contains(i))
            .map(|(_, p)| p)
            .collect()
    }

    /// A member's own type parameters, bound in a scope of its own.
    fn member_scope(
        &mut self,
        m: &abi::Member,
        cx: &Context<'_>,
        parent: ScopeId,
    ) -> (ScopeId, Vec<pm::TypeParam>) {
        let scope = self.gctx.create_child_scope(parent);
        let cx = cx.with_tparams(&m.tparams);
        let mut params = self.type_params(&m.tparams, &cx, scope);
        self.gctx
            .scopes
            .bind_type_params_keeping(scope, &mut params, |_| true);
        (scope, params)
    }

    fn params(&self, m: &abi::Member, cx: &Context<'_>, scope: ScopeId) -> Vec<pm::Param> {
        let spread = |name: &str| {
            m.meta.attrs.js.args().is_some_and(|args| {
                args.iter()
                    .any(|a| matches!(a, abi::Telem::Spread(n) if n == name))
            })
        };
        m.params
            .iter()
            .map(|p| pm::Param {
                name: snake(&p.name),
                js_name: None,
                type_ref: self.raise(&p.ty, cx, scope),
                optional: false,
                variadic: spread(&p.name),
                slice_mode: None,
            })
            .collect()
    }

    fn fill(&mut self) {
        for i in 0..self.slots.len() {
            let id = self.slots[i].id;
            let place = self.slots[i].place.clone();
            let body = self.slots[i].body;
            let cx = self.cx(&place);
            let kind = match &self.slots[i].pending {
                Pending::Class(c) => {
                    let c = *c;
                    self.class(c, &place, &cx, body)
                }
                Pending::Alias(a) => {
                    let a = *a;
                    let cx = cx.with_tparams(&a.tparams);
                    TypeKind::TypeAlias(pm::TypeAliasDecl {
                        name: js_name_of(&a.meta, &a.name).to_string(),
                        type_params: self.kept_params(&a.tparams, &cx, body),
                        target: self.raise(&a.ty, &cx, body),
                        from_module: None,
                        body_scope: body,
                    })
                }
                Pending::Enum(e) => {
                    let e = *e;
                    self.unit_enum(e, &place)
                }
                Pending::Union(e) => {
                    let e = *e;
                    TypeKind::TypeAlias(pm::TypeAliasDecl {
                        name: js_name_of(&e.meta, &e.name).to_string(),
                        type_params: Vec::new(),
                        target: self.arms(&place.loc(&e.name), None, e, body),
                        from_module: None,
                        body_scope: body,
                    })
                }
                Pending::Constructs(cs) => {
                    let cs = cs.clone();
                    self.constructs(&cs, &cx, body)
                }
                Pending::Function(ms) => {
                    let ms = ms.clone();
                    self.function(&ms, &cx, body)
                }
                Pending::Variable(m, written) => {
                    let (m, written) = (*m, *written);
                    let name = ir_types::js_name(m).unwrap_or_default().to_string();
                    TypeKind::Variable(pm::VariableDecl {
                        name: snake(&name),
                        js_name: name,
                        type_ref: self.raise(&m.result, &cx, place.scope),
                        is_const: !written,
                        constructs: Vec::new(),
                        type_of: None,
                    })
                }
            };
            self.gctx.get_type_mut(id).kind = kind;
        }
    }

    fn function(&mut self, ms: &[&abi::Member], cx: &Context<'_>, body: ScopeId) -> TypeKind {
        let js_name = ir_types::js_name(ms[0]).unwrap_or_default().to_string();
        let mut overloads = Vec::new();
        for (i, m) in ms.iter().enumerate() {
            let parent = self.gctx.scopes.get(body).parent.unwrap_or(body);
            let (scope, type_params) = match i {
                0 => {
                    let mcx = cx.with_tparams(&m.tparams);
                    let mut params = self.type_params(&m.tparams, &mcx, body);
                    self.gctx
                        .scopes
                        .bind_type_params_keeping(body, &mut params, |_| true);
                    (body, params)
                }
                _ => self.member_scope(m, cx, parent),
            };
            let mcx = cx.with_tparams(&m.tparams);
            overloads.push(pm::FunctionOverload {
                type_params,
                params: self.params(m, &mcx, scope),
                return_type: self.raise(&m.result, &mcx, scope),
                body_scope: scope,
                throws: self.throws(m.throws.as_ref(), &mcx),
                rejects: self.rejects(&m.result, &mcx),
                async_modifier: false,
                doc: m.meta.doc.clone(),
            });
        }
        let first = overloads.remove(0);
        TypeKind::Function(pm::FunctionDecl {
            name: snake(&js_name),
            js_name,
            type_params: first.type_params,
            params: first.params,
            return_type: first.return_type,
            overloads,
            throws: first.throws.clone(),
            rejects: first.rejects.clone(),
            async_modifier: false,
            body_scope: first.body_scope,
        })
    }

    /// The variable whose construct signatures `@js(new = …)` members name.
    fn constructs(
        &mut self,
        cs: &[(&'a abi::Class, &'a abi::Member)],
        cx: &Context<'_>,
        body: ScopeId,
    ) -> TypeKind {
        let js_name = match cs[0].1.meta.attrs.js.new_value() {
            Some(p) => p.segments.last().cloned().unwrap_or_default(),
            None => String::new(),
        };
        let mut constructs = Vec::new();
        for (c, m) in cs {
            let scope = self.gctx.create_child_scope(body);
            let all: Vec<abi::TypeParam> = c.tparams.iter().chain(&m.tparams).cloned().collect();
            let mcx = cx.with_tparams(&all);
            let mut type_params = self.type_params(&all, &mcx, scope);
            self.gctx
                .scopes
                .bind_type_params_keeping(scope, &mut type_params, |_| true);
            let generic_args = c
                .tparams
                .iter()
                .map(|p| TypeRef::Reference {
                    segments: vec![p.name.clone()],
                    generic_args: Vec::new(),
                })
                .collect();
            constructs.push(pm::FunctionDecl {
                name: snake(&js_name),
                js_name: js_name.clone(),
                type_params,
                params: self.params(m, &mcx, scope),
                return_type: TypeRef::Reference {
                    segments: vec![js_name_of(&c.meta, &c.name).to_string()],
                    generic_args,
                },
                overloads: Vec::new(),
                throws: self.throws(m.throws.as_ref(), &mcx),
                rejects: self.rejects(&m.result, &mcx),
                async_modifier: false,
                body_scope: scope,
            });
        }
        TypeKind::Variable(pm::VariableDecl {
            name: snake(&js_name),
            js_name,
            type_ref: TypeRef::Any,
            is_const: true,
            constructs,
            type_of: None,
        })
    }

    /// The error classes a throws enum's arms test for.
    fn throws(&self, path: Option<&abi::Path>, cx: &Context<'_>) -> pm::Throws {
        let Some(Target::Decl(_, TypeDecl::Enum(e))) =
            path.and_then(|p| self.symbols.resolve(p, cx))
        else {
            return pm::Throws::None;
        };
        let classes: Vec<TypeRef> = e
            .arms
            .iter()
            .filter_map(|a| a.meta.attrs.js.classes())
            .flatten()
            .map(|c| TypeRef::Reference {
                segments: c.class.segments.clone(),
                generic_args: Vec::new(),
            })
            .collect();
        match classes.is_empty() {
            true => pm::Throws::None,
            false => pm::Throws::Type(TypeRef::union(classes)),
        }
    }

    fn rejects(&self, result: &abi::Type, cx: &Context<'_>) -> pm::Throws {
        match result {
            abi::Type::Future(_, e) => self.throws(Some(e), cx),
            _ => pm::Throws::None,
        }
    }

    fn unit_enum(&mut self, e: &'a abi::Enum, place: &Place) -> TypeKind {
        let name = js_name_of(&e.meta, &e.name).to_string();
        let loc = place.loc(&e.name);
        let flat = enums::flatten(
            &self.symbols,
            EnumRef {
                loc: Some(loc),
                lib: None,
                decl: e,
            },
        );
        let Ok(flat) = flat else {
            return TypeKind::StringEnum(pm::StringEnumDecl {
                name,
                variants: Vec::new(),
            });
        };
        match flat.shape {
            Shape::Carrier(_) => TypeKind::NumericEnum(pm::NumericEnumDecl {
                name,
                variants: flat
                    .arms
                    .iter()
                    .map(|a| pm::NumericEnumVariant {
                        rust_name: a.arm.name.clone(),
                        js_name: js_name_of(&a.arm.meta, &a.arm.name).to_string(),
                        value: a.value,
                        doc: a.arm.meta.doc.clone(),
                    })
                    .collect(),
            }),
            _ => TypeKind::StringEnum(pm::StringEnumDecl {
                name,
                variants: flat
                    .arms
                    .iter()
                    .map(|a| pm::StringEnumVariant {
                        rust_name: a.arm.name.clone(),
                        js_value: a
                            .arm
                            .meta
                            .attrs
                            .js
                            .literal()
                            .unwrap_or_default()
                            .to_string(),
                    })
                    .collect(),
            }),
        }
    }

    fn class(
        &mut self,
        c: &'a abi::Class,
        place: &Place,
        cx: &Context<'_>,
        body: ScopeId,
    ) -> TypeKind {
        let cx = cx.with_class(c);
        let name = js_name_of(&c.meta, &c.name).to_string();
        let type_params = self.kept_params(&c.tparams, &cx, body);
        let extends: Vec<pm::Heritage> = c
            .extends
            .iter()
            .map(|r| pm::Heritage {
                type_ref: self.raise(&abi::Type::Named(r.clone()), &cx, body),
                scope: body,
            })
            .collect();
        let mut members = Vec::new();
        let mut symbols = Vec::new();
        let mut seen: HashSet<(u8, String)> = HashSet::new();
        let dictionary = c.members.iter().any(object_new);
        for m in &c.members {
            let js = &m.meta.attrs.js;
            if object_new(m) || js.contains(&abi::JsEntry::Index) || js.new_value().is_some() {
                continue;
            }
            if js.symbol().is_some() && !matches!(m.kind, abi::MemberKind::Method(_)) {
                continue;
            }
            let name = ir_types::js_name(m).unwrap_or_default().to_string();
            let doc = m.meta.doc.clone();
            match (&m.kind, m.is_static) {
                (abi::MemberKind::New(_), _) => {
                    let (scope, type_params) = self.member_scope(m, &cx, body);
                    let mcx = cx.with_tparams(&m.tparams);
                    members.push(pm::Member::Constructor(pm::ConstructorMember {
                        scope,
                        type_params,
                        params: self.params(m, &mcx, scope),
                        result: None,
                        doc,
                        throws: self.throws(m.throws.as_ref(), &mcx),
                    }));
                }
                (abi::MemberKind::Method(_), is_static) => {
                    let (scope, type_params) = self.member_scope(m, &cx, body);
                    let mcx = cx.with_tparams(&m.tparams);
                    let params = self.params(m, &mcx, scope);
                    let return_type = self.raise(&m.result, &mcx, scope);
                    if let Some(symbol) = js.symbol() {
                        let names = match symbol {
                            "iterator" => Some(("iterator", "[Symbol.iterator]")),
                            "asyncIterator" => Some(("async_iterator", "[Symbol.asyncIterator]")),
                            _ => None,
                        };
                        if let Some((name, js_name)) = names.filter(|_| !is_static) {
                            symbols.push(pm::Member::Method(pm::MethodMember {
                                name: name.into(),
                                js_name: js_name.into(),
                                type_params,
                                params,
                                return_type,
                                optional: false,
                                doc,
                                throws: self.throws(m.throws.as_ref(), &mcx),
                                rejects: self.rejects(&m.result, &mcx),
                                async_modifier: false,
                                body_scope: scope,
                            }));
                        }
                        continue;
                    }
                    members.push(match is_static {
                        true => pm::Member::StaticMethod(pm::StaticMethodMember {
                            name: snake(&name),
                            js_name: name,
                            type_params,
                            params,
                            return_type,
                            doc,
                            throws: self.throws(m.throws.as_ref(), &mcx),
                            rejects: self.rejects(&m.result, &mcx),
                            async_modifier: false,
                            body_scope: scope,
                        }),
                        false => pm::Member::Method(pm::MethodMember {
                            name: snake(&name),
                            js_name: name,
                            type_params,
                            params,
                            return_type,
                            optional: false,
                            doc,
                            throws: self.throws(m.throws.as_ref(), &mcx),
                            rejects: self.rejects(&m.result, &mcx),
                            async_modifier: false,
                            body_scope: scope,
                        }),
                    });
                }
                (abi::MemberKind::Get(_), is_static) => {
                    if !seen.insert((is_static as u8, name.clone())) {
                        continue;
                    }
                    let type_ref = self.raise(&m.result, &cx, body);
                    members.push(match is_static {
                        true => pm::Member::StaticGetter(pm::StaticGetterMember {
                            scope: body,
                            js_name: name,
                            type_ref,
                            optional: false,
                            doc,
                            throws: self.throws(m.throws.as_ref(), &cx),
                        }),
                        false => pm::Member::Getter(pm::GetterMember {
                            scope: body,
                            js_name: name,
                            type_ref,
                            optional: false,
                            doc,
                            throws: self.throws(m.throws.as_ref(), &cx),
                        }),
                    });
                }
                (abi::MemberKind::Set(_), is_static) => {
                    if !seen.insert((2 + is_static as u8, name.clone())) {
                        continue;
                    }
                    let type_ref = match m.params.first() {
                        Some(p) => self.raise(&p.ty, &cx, body),
                        None => TypeRef::Any,
                    };
                    members.push(match is_static {
                        true => pm::Member::StaticSetter(pm::StaticSetterMember {
                            scope: body,
                            js_name: name,
                            type_ref,
                            doc,
                        }),
                        false => pm::Member::Setter(pm::SetterMember {
                            scope: body,
                            js_name: name,
                            type_ref,
                            doc,
                            slice_mode: None,
                        }),
                    });
                }
            }
        }
        if !symbols.is_empty() {
            self.gctx.scopes.add_symbol_members(body, &name, symbols);
        }
        let _ = place;
        match c.kind {
            abi::ClassKind::Class => TypeKind::Class(pm::ClassDecl {
                name: name.clone(),
                js_name: name,
                type_params,
                extends: extends.into_iter().next(),
                implements: Vec::new(),
                is_abstract: false,
                members,
                type_module_context: place.context(),
                body_scope: body,
            }),
            abi::ClassKind::Interface => {
                let classification = if dictionary {
                    pm::InterfaceClassification::Dictionary
                } else if members.is_empty() {
                    pm::InterfaceClassification::Unclassified
                } else {
                    pm::InterfaceClassification::ClassLike
                };
                TypeKind::Interface(pm::InterfaceDecl {
                    name: name.clone(),
                    js_name: name,
                    type_params,
                    extends,
                    members,
                    construct: Vec::new(),
                    classification,
                    body_scope: body,
                })
            }
        }
    }

    /// `t` in the model's types, as it reads where `cx` and `scope` are.
    fn raise(&self, t: &abi::Type, cx: &Context<'_>, scope: ScopeId) -> TypeRef {
        use abi::Type as T;
        let r = |t: &abi::Type| self.raise(t, cx, scope);
        match t {
            T::Unit => TypeRef::Void,
            T::UnitBox => TypeRef::Undefined,
            T::Never => TypeRef::Never,
            T::Str | T::StrBox => TypeRef::String,
            T::Any => TypeRef::Any,
            T::Scalar(s) | T::ScalarBox(s) => scalar(*s),
            T::BigInt | T::BigIntBox => TypeRef::BigInt,
            T::Buffer => TypeRef::union([TypeRef::ident("ArrayBuffer"), TypeRef::ArrayBufferView]),
            T::View { elem, .. } if **elem == T::Buffer => {
                TypeRef::TypedSlice(pm::TypedArrayElement::U8, pm::SharedMemory::Accepted)
            }
            T::Vec(e) | T::VecBox(e) | T::View { elem: e, .. } => match &**e {
                T::Scalar(s) => match element(*s) {
                    Some(e) => TypeRef::TypedSlice(e, pm::SharedMemory::Accepted),
                    None => TypeRef::Any,
                },
                _ => TypeRef::Any,
            },
            T::Array(e) | T::ArrBox(e) => TypeRef::Array(Box::new(r(e))),
            T::Tuple(ts) | T::TupleBox(ts) => TypeRef::Tuple(ts.iter().map(r).collect()),
            T::Future(inner, _) => TypeRef::generic("Promise", vec![r(inner)]),
            T::Fn(f) => TypeRef::Function(pm::FunctionSig {
                params: f
                    .params
                    .iter()
                    .enumerate()
                    .map(|(i, t)| pm::Param {
                        name: format!("arg{i}"),
                        js_name: None,
                        type_ref: r(t),
                        optional: false,
                        variadic: f.rest && i + 1 == f.params.len(),
                        slice_mode: None,
                    })
                    .collect(),
                return_type: Box::new(r(&f.result)),
            }),
            T::Nullable(inner, _) if **inner == T::Any => TypeRef::Any,
            T::Nullable(inner, null) => {
                let absent = match null {
                    true => TypeRef::Null,
                    false => TypeRef::Undefined,
                };
                TypeRef::union([r(inner), absent])
            }
            T::Lit(l) => match l {
                abi::Literal::Str(s) => TypeRef::StringLiteral(s.clone()),
                abi::Literal::Int(n) => TypeRef::NumberLiteral(*n as f64),
                abi::Literal::Bool(b) => TypeRef::BooleanLiteral(*b),
                abi::Literal::Null => TypeRef::Null,
            },
            T::Index(m, k) => TypeRef::IndexedAccess(Box::new(r(m)), Box::new(r(k))),
            T::Named(n) => self.named(n, cx, scope),
        }
    }

    fn named(&self, r: &abi::TypeRef, cx: &Context<'_>, scope: ScopeId) -> TypeRef {
        if r.args.is_empty() && r.path.segments == [ts_gen_abi::layout::SYMBOL] {
            return TypeRef::Symbol;
        }
        let segments = ir_types::ts_segments(&r.path);
        let bare = |segments: Vec<String>| TypeRef::Reference {
            segments,
            generic_args: Vec::new(),
        };
        let (loc, decl) = match self.symbols.resolve(&r.path, cx) {
            Some(Target::Decl(loc, decl)) => (loc.clone(), decl),
            Some(Target::Assoc) => {
                let row = cx.assoc(&r.path).and_then(|a| a.rows.first());
                return match row {
                    Some((_, row)) => self.raise(&row.clone(), cx, scope),
                    None => TypeRef::Any,
                };
            }
            _ => return bare(segments),
        };
        let declared = self.ids.get(&loc).copied();
        let lib = self
            .own
            .resolve(&loc.absolute(), &Context::default())
            .is_none();
        match (declared, decl) {
            (None, TypeDecl::Enum(e)) => {
                self.arms(&loc, self.symbols.lib_of(&r.path, cx), e, scope)
            }
            (None, TypeDecl::Class(c)) => {
                if segments == ["ArrayBufferView"] {
                    return TypeRef::ArrayBufferView;
                }
                if lib && segments == ["Object"] {
                    return TypeRef::Object;
                }
                if index_only(c) {
                    let key = match c.name.as_str() {
                        "NumberRecord" => TypeRef::Number,
                        _ => TypeRef::String,
                    };
                    let value = match r.args.first() {
                        Some(v) => self.raise(v, cx, scope),
                        None => TypeRef::Any,
                    };
                    return TypeRef::generic("Record", vec![key, value]);
                }
                let generic_args = self.args(r, &c.tparams, &[], cx, scope);
                TypeRef::Reference {
                    segments,
                    generic_args,
                }
            }
            (None, TypeDecl::Alias(a)) => {
                let generic_args = self.args(r, &a.tparams, &[], cx, scope);
                TypeRef::Reference {
                    segments,
                    generic_args,
                }
            }
            (Some(id), decl) => {
                let tparams = match decl {
                    TypeDecl::Class(c) => &c.tparams[..],
                    TypeDecl::Alias(a) => &a.tparams[..],
                    TypeDecl::Enum(_) => &[],
                };
                let body = self.slots.iter().find(|s| s.id == id).map(|s| s.body);
                let erased = match body {
                    Some(body) => self.gctx.scopes.erased_positions(body).to_vec(),
                    None => Vec::new(),
                };
                let generic_args = self.args(r, tparams, &erased, cx, scope);
                // The declaration's JS names, as the model binds them.
                let js = self.symbols.js_path(loc.module.as_deref(), &loc.path);
                let n = segments.len().min(js.len());
                let segments: Vec<String> = js[js.len() - n..].to_vec();
                let lexical = r.path.base == abi::Base::Lexical
                    && self.gctx.resolve_path(scope, &segments.join(".")) == Some(id);
                TypeRef::Reference {
                    segments: match lexical || self.import(scope, &segments, id) {
                        true => segments,
                        false => vec![
                            ts_gen_model::context::DECLARED.into(),
                            id.index().to_string(),
                        ],
                    },
                    generic_args,
                }
            }
        }
    }

    /// An enum as the union of its arms, which hold it where it recurs.
    fn arms(&self, loc: &Location, lib: Option<usize>, e: &abi::Enum, scope: ScopeId) -> TypeRef {
        if self.reading.borrow().contains(loc) {
            return TypeRef::Any;
        }
        let flat = enums::flatten(
            &self.symbols,
            EnumRef {
                loc: Some(loc.clone()),
                lib,
                decl: e,
            },
        );
        let Ok(flat) = flat else {
            return TypeRef::Any;
        };
        self.reading.borrow_mut().push(loc.clone());
        let carrier = matches!(flat.shape, Shape::Carrier(_));
        let mut arms = Vec::new();
        for a in &flat.arms {
            let acx = a.owner.context();
            arms.push(match &a.arm.payload[..] {
                [] if carrier => TypeRef::NumberLiteral(a.value as f64),
                [] => match a.arm.meta.attrs.js.literal() {
                    Some(l) => TypeRef::StringLiteral(l.to_string()),
                    None => TypeRef::Any,
                },
                [p] => self.raise(&p.clone(), &acx, scope),
                ps => TypeRef::Tuple(
                    ps.iter()
                        .map(|p| self.raise(&p.clone(), &acx, scope))
                        .collect(),
                ),
            });
        }
        self.reading.borrow_mut().pop();
        TypeRef::union(arms)
    }

    /// Bind `id` by its own name in the module `scope` is in, where the
    /// name is free there.
    fn import(&self, scope: ScopeId, segments: &[String], id: TypeId) -> bool {
        let [name] = segments else {
            return false;
        };
        let mut root = scope;
        while let Some(parent) = self.gctx.scopes.get(root).parent {
            if parent == self.file {
                break;
            }
            root = parent;
        }
        let mut imports = self.imports.borrow_mut();
        if let Some((.., bound)) = imports.iter().find(|(s, n, _)| *s == root && n == name) {
            return *bound == id;
        }
        if self.gctx.scopes.resolve_binding(scope, name).is_some() {
            return false;
        }
        imports.push((root, name.clone(), id));
        true
    }

    /// The arguments of `r`, bare where each is its parameter's default,
    /// less those at `erased` positions.
    fn args(
        &self,
        r: &abi::TypeRef,
        tparams: &[abi::TypeParam],
        erased: &[usize],
        cx: &Context<'_>,
        scope: ScopeId,
    ) -> Vec<TypeRef> {
        let defaults = r.args.len() == tparams.len()
            && r.args
                .iter()
                .zip(tparams)
                .all(|(a, p)| p.default.as_ref() == Some(a));
        if defaults {
            return Vec::new();
        }
        r.args
            .iter()
            .enumerate()
            .filter(|(i, _)| !erased.contains(i))
            .map(|(_, a)| match self.raise(a, cx, scope) {
                TypeRef::Void => TypeRef::Undefined,
                a => a,
            })
            .collect()
    }
}

fn snake(name: &str) -> String {
    ts_gen_model::util::naming::to_snake_case(name)
}

fn element(s: abi::Scalar) -> Option<pm::TypedArrayElement> {
    use abi::Scalar as S;
    use pm::TypedArrayElement as E;
    Some(match s {
        S::I8 => E::I8,
        S::U8 => E::U8,
        S::I16 => E::I16,
        S::U16 => E::U16,
        S::I32 => E::I32,
        S::U32 => E::U32,
        S::F32 => E::F32,
        S::F64 => E::F64,
        S::I64 => E::I64,
        S::U64 => E::U64,
        _ => return None,
    })
}

fn scalar(s: abi::Scalar) -> TypeRef {
    use abi::Scalar as S;
    use pm::AbiScalar as A;
    match s {
        S::Bool => TypeRef::Boolean,
        S::F64 => TypeRef::Number,
        S::I64 => TypeRef::BigInt,
        S::I8 => TypeRef::AbiScalar(A::I8),
        S::U8 => TypeRef::AbiScalar(A::U8),
        S::I16 => TypeRef::AbiScalar(A::I16),
        S::U16 => TypeRef::AbiScalar(A::U16),
        S::I32 => TypeRef::AbiScalar(A::I32),
        S::U32 => TypeRef::AbiScalar(A::U32),
        S::F32 => TypeRef::AbiScalar(A::F32),
        S::I53 => TypeRef::AbiScalar(A::I53),
        S::U53 => TypeRef::AbiScalar(A::U53),
        S::F16 => TypeRef::AbiScalar(A::F16),
        S::U64 => TypeRef::AbiScalar(A::U64),
    }
}
