//! The output surface: what the generated bindings expose.
//!
//! What is emitted is what the roots hold in the IR ([`surface`]): its
//! globals, the selected modules and the selected declarations
//! (`--export Request`), each whole, and as a type every declaration their
//! signatures reach, so every reference in the output has a declaration to
//! name. A declaration is emitted under the names its module exports it by.

use std::borrow::Cow;
use std::collections::{HashMap, HashSet};

use ts_gen_abi::ir as abi;
use ts_gen_abi::resolve::Location;
use ts_gen_abi::surface::{self, Held, Root};
use ts_gen_model::context::TypeId;
use ts_gen_model::ir::{Member, TypeDeclaration, TypeKind, TypeRef};

use super::model::Model;
use super::{ExportSpec, GenerateOptions};

/// The declarations emitted, by id, each in the forms it is emitted in: a
/// function or variable once per public name, anything else once.
pub struct Surface<'d> {
    items: HashMap<TypeId, Vec<Cow<'d, TypeDeclaration>>>,
    names: HashMap<TypeId, Vec<String>>,
    mod_names: HashMap<TypeId, String>,
    type_names: HashMap<TypeId, String>,
    /// The `--export` roots that name nothing in the IR.
    pub missing: Vec<String>,
}

impl<'d> Surface<'d> {
    /// The surface `options` selects of `model`, built from `ir`. No
    /// selection means the IR's globals.
    pub fn build(model: &'d Model, ir: &abi::Ir, options: &GenerateOptions) -> Self {
        let gctx = &model.gctx;
        let externalised = super::typemap::externalised_modules(&model.module, gctx);
        let root = |spec: &ExportSpec| match spec {
            ExportSpec::File(_) => Some(Root::Global),
            ExportSpec::Module(m) => (!externalised.contains(m)).then(|| Root::Module(m.clone())),
            ExportSpec::Decl(path) => Some(Root::Decl(abi::Path::new(path.split('.')))),
        };
        let mut roots: Vec<Root> = options.exports.iter().filter_map(root).collect();
        if options.exports.is_empty() {
            roots.push(Root::Global);
        }
        // Reach stops at a module `--external` maps, as at a lib.
        let mut ir = Cow::Borrowed(ir);
        if !externalised.is_empty() {
            let mapped =
                |d: &abi::Decl| matches!(d, abi::Decl::Module(m) if externalised.contains(&m.spec));
            ir.to_mut().items.retain(|d| !mapped(d));
        }
        let held = surface::surface(&ir, &[super::std_ir()], &roots);
        let mut builder = Builder {
            model,
            ir: &ir,
            held: &held,
            lone: HashSet::new(),
            parents: HashMap::new(),
            items: HashMap::new(),
            names: HashMap::new(),
        };
        if !options.experimental_generic_mono {
            lone_literals(&ir.items, &mut builder.lone);
        }
        for &id in &model.module.types {
            builder.emit(id, None);
        }
        let mod_names = builder.name_namespaces();
        let type_names = builder.name_types();
        let mut missing: Vec<String> = held
            .missing()
            .iter()
            .map(|root| match root {
                Root::Module(spec) => spec.clone(),
                Root::Decl(path) => path.segments.join("."),
                Root::Ir | Root::Global => unreachable!("holds whatever the IR has"),
            })
            .collect();
        missing.sort();
        Surface {
            items: builder.items,
            names: builder.names,
            mod_names,
            type_names,
            missing,
        }
    }

    /// Every declaration of a parsed `module`, as declared.
    #[cfg(test)]
    pub fn whole(
        module: &ts_gen_model::ir::Module,
        gctx: &'d ts_gen_model::context::GlobalContext,
    ) -> Self {
        let mut items = HashMap::new();
        let mut ids = module.types.clone();
        while let Some(id) = ids.pop() {
            let decl = gctx.get_type(id);
            if let TypeKind::Namespace(ns) = &decl.kind {
                ids.extend(&ns.declarations);
            }
            items.insert(id, vec![Cow::Borrowed(decl)]);
        }
        Surface {
            items,
            names: HashMap::new(),
            mod_names: HashMap::new(),
            type_names: HashMap::new(),
            missing: Vec::new(),
        }
    }

    /// The types emitted under another Rust name than their own: one its
    /// container doesn't export takes a suffix where an exported one has
    /// its name, as a namespace does (see [`Surface::mod_name`]).
    pub fn type_names(&self) -> &HashMap<TypeId, String> {
        &self.type_names
    }

    /// Every declaration emitted, a namespace's members among them.
    pub fn emitted(&self) -> HashSet<TypeId> {
        let kept = |(id, forms): (&TypeId, &Vec<_>)| (!forms.is_empty()).then_some(*id);
        self.items.iter().filter_map(kept).collect()
    }

    /// The forms `id` is emitted in, empty if it is not emitted.
    pub fn get(&self, id: TypeId) -> &[Cow<'d, TypeDeclaration>] {
        self.items.get(&id).map_or(&[], Vec::as_slice)
    }

    /// The public names a type or namespace is exported under, `default`
    /// last: those its module's export list gives a top-level declaration
    /// of a block, whether or not the module is a root, and its own
    /// anywhere else. Empty for a value, which has a form per name instead.
    pub fn names(&self, id: TypeId) -> &[String] {
        self.names.get(&id).map_or(&[], Vec::as_slice)
    }

    /// The name the type `id`, whose own name is `own`, binds by in JS: its
    /// own when exported under it or not exported, else the first it is
    /// exported under (`export { make as create }` makes `create.helper`).
    pub fn js_name<'n>(&'n self, id: TypeId, own: &'n str) -> &'n str {
        match self.names(id) {
            [first, ..] if !self.names(id).iter().any(|n| n == own) => first,
            _ => own,
        }
    }

    /// The `pub mod` name of the namespace `id`, whose own name is `own`:
    /// its own when exported under it or not exported by name, else the
    /// first name it is exported under (`export { N as M }` makes `m`).
    /// Each other public name aliases it. A namespace its container doesn't
    /// export by name takes a suffix where an exported one has its name.
    pub fn mod_name(&self, id: TypeId, own: &str) -> String {
        self.mod_names
            .get(&id)
            .cloned()
            .unwrap_or_else(|| exported_mod_name(&[], own))
    }

    /// The JS module specifiers with an emitted declaration.
    pub fn modules(&self) -> HashSet<String> {
        self.items
            .values()
            .flatten()
            .filter_map(|decl| decl.module_context.specifier())
            .map(|m| m.to_string())
            .collect()
    }
}

struct Builder<'a, 'd> {
    model: &'d Model,
    ir: &'a abi::Ir,
    held: &'a surface::Surface,
    /// The enums that stand for one literal each (IR.md §8), by name,
    /// where nothing reads them: erased, a literal-only type parameter
    /// reads at its bound.
    lone: HashSet<&'a str>,
    /// Each emitted namespace member's namespace.
    parents: HashMap<TypeId, TypeId>,
    items: HashMap<TypeId, Vec<Cow<'d, TypeDeclaration>>>,
    names: HashMap<TypeId, Vec<String>>,
}

impl<'d> Builder<'_, 'd> {
    /// Emit `id`, a member of the namespace `parent`, in the forms the
    /// surface holds it in. Returns whether it holds any.
    fn emit(&mut self, id: TypeId, parent: Option<TypeId>) -> bool {
        let gctx = &self.model.gctx;
        let decl = gctx.get_type(id);
        let forms = match &decl.kind {
            // A namespace is the path to what it holds.
            TypeKind::Namespace(ns) => {
                let held = ns.declarations.iter().filter(|&&m| self.emit(m, Some(id)));
                if held.count() == 0 {
                    return false;
                }
                let names = self.exported(&self.model.values[&id], &ns.name);
                self.names.insert(id, names);
                vec![Cow::Borrowed(decl)]
            }
            TypeKind::Function(_) | TypeKind::Variable(_) => {
                let loc = &self.model.values[&id];
                let Some(decl) = self.value(decl, loc) else {
                    return false;
                };
                let js_name = match &decl.kind {
                    TypeKind::Variable(v) => &v.js_name,
                    TypeKind::Function(f) => &f.js_name,
                    _ => unreachable!(),
                };
                let names = self.exported(loc, js_name);
                export_value(decl, &names)
            }
            _ => {
                let loc = &self.model.locations[&id];
                let Some(held) = self.held.ty(loc).filter(|_| !self.lone_literal(decl, loc)) else {
                    return false;
                };
                let names = self.exported(loc, decl.kind.name());
                let forms = export_type(decl, held, &names);
                self.names.insert(id, names);
                forms
            }
        };
        self.items.insert(id, forms);
        self.parents.extend(parent.map(|parent| (id, parent)));
        true
    }

    /// Whether `decl`, stated at `loc`, is an enum of one literal that
    /// nothing reads.
    fn lone_literal(&self, decl: &TypeDeclaration, loc: &Location) -> bool {
        let one = matches!(&decl.kind, TypeKind::StringEnum(e) if e.variants.len() == 1);
        one && loc
            .path
            .last()
            .is_some_and(|n| self.lone.contains(n.as_str()))
    }

    /// The function or variable `decl`, stated at `loc`, as far as it is
    /// held: an enum's static with its enum's value, and a variable's
    /// construct signature with its class's (`@js(new = ...)`).
    fn value(&self, decl: &'d TypeDeclaration, loc: &Location) -> Option<Cow<'d, TypeDeclaration>> {
        let gctx = &self.model.gctx;
        let whole = |loc: &Location| self.held.ty(loc) == Some(Held::Whole);
        let owner = Location {
            module: loc.module.clone(),
            path: loc.path[..loc.path.len() - 1].to_vec(),
        };
        let constructs = match &decl.kind {
            TypeKind::Variable(v) if !v.constructs.is_empty() => &v.constructs,
            _ => return (self.held.value(loc) || whole(&owner)).then_some(Cow::Borrowed(decl)),
        };
        let class = |f: &ts_gen_model::ir::FunctionDecl| match &f.return_type {
            TypeRef::Reference { segments, .. } => {
                let id = gctx.resolve_path(f.body_scope, &segments.join("."));
                id.and_then(|id| self.model.locations.get(&id))
            }
            _ => None,
        };
        let kept = constructs.iter().filter(|f| class(f).is_some_and(whole));
        let kept: Vec<_> = kept.cloned().collect();
        if kept.len() == constructs.len() {
            return Some(Cow::Borrowed(decl));
        }
        let mut decl = decl.clone();
        if let TypeKind::Variable(v) = &mut decl.kind {
            v.constructs = kept;
        }
        let any = matches!(&decl.kind, TypeKind::Variable(v) if !v.constructs.is_empty());
        any.then_some(Cow::Owned(decl))
    }

    /// The names the declaration at `loc`, whose own is `own`, is exported
    /// under: see [`Surface::names`].
    fn exported(&self, loc: &Location, own: &str) -> Vec<String> {
        let (Some(spec), [name]) = (&loc.module, &loc.path[..]) else {
            return vec![own.to_string()];
        };
        let mut names = self.held.exported_as(loc).to_vec();
        // The value a constructor runs is no declaration: its list names it.
        if names.is_empty() {
            let lists = self.ir.items.iter().filter_map(|d| match d {
                abi::Decl::Module(m) if m.spec == *spec => m.exports.as_ref(),
                _ => None,
            });
            let entries = lists.flatten().filter(|e| e.name == *name);
            names.extend(entries.map(|e| e.public().to_string()));
        }
        names.sort_by_key(|n| n == "default");
        names
    }

    /// Give each emitted namespace its `pub mod` name. A container's
    /// exports and locals are separate in TypeScript, but Rust has one
    /// namespace: the exported namespaces and their aliases take their
    /// names, and one not exported by name (a local or the default export)
    /// takes a suffix where its name is taken.
    fn name_namespaces(&self) -> HashMap<TypeId, String> {
        let gctx = &self.model.gctx;
        let own = |id: TypeId| gctx.get_type(id).kind.name();
        let mut mod_names = HashMap::new();
        for ids in self.containers(|kind| matches!(kind, TypeKind::Namespace(_))) {
            let mut taken = ts_gen_model::util::naming::LocalScope::default();
            let by_name = |id: &TypeId| self.names[id].iter().any(|n| n != "default");
            let (exported, local): (Vec<_>, Vec<_>) = ids.into_iter().partition(by_name);
            // Exported namespaces whose Rust names coincide (`Ns` and `ns`)
            // share a module, which holds their distinct bindings.
            for id in exported {
                let names = &self.names[&id];
                let name = exported_mod_name(names, own(id));
                taken.claim(name.clone());
                for public in names.iter().filter(|&p| p != "default") {
                    taken.claim(ts_gen_model::util::naming::to_snake_case(public));
                }
                mod_names.insert(id, name);
            }
            for id in local {
                let name = taken.declare(
                    &ts_gen_model::util::naming::to_snake_case(own(id)),
                    ts_gen_model::util::naming::Suffix::Snake,
                );
                mod_names.insert(id, name);
            }
        }
        mod_names
    }

    /// Rename each emitted type its module doesn't export whose name an
    /// exported type of the module has, or an earlier local (a block's
    /// local `interface H` beside another block's exported `H`).
    fn name_types(&mut self) -> HashMap<TypeId, String> {
        let gctx = &self.model.gctx;
        let own = |id: TypeId| gctx.get_type(id).kind.name();
        let is_type = |kind: &TypeKind| {
            !matches!(
                kind,
                TypeKind::Namespace(_) | TypeKind::Function(_) | TypeKind::Variable(_)
            )
        };
        let mut renamed = HashMap::new();
        for ids in self.containers(is_type) {
            let mut taken = ts_gen_model::util::naming::LocalScope::default();
            let (exported, local): (Vec<_>, Vec<_>) =
                ids.into_iter().partition(|id| !self.names[id].is_empty());
            for id in exported {
                taken.claim(own(id));
                for public in self.names[&id].iter().filter(|&p| p != "default") {
                    taken.claim(public.clone());
                }
            }
            for id in local {
                let name = taken.declare(own(id), ts_gen_model::util::naming::Suffix::Pascal);
                if name != own(id) {
                    if let Some(form) = self.items.get_mut(&id).and_then(|f| f.first_mut()) {
                        rename_type(&mut form.to_mut().kind, &name);
                    }
                    renamed.insert(id, name);
                }
            }
        }
        renamed
    }

    /// The emitted declarations of a kind `of` accepts, in declaration
    /// order, by container: a namespace, or a module's top level.
    fn containers(&self, of: impl Fn(&TypeKind) -> bool) -> Vec<Vec<TypeId>> {
        let gctx = &self.model.gctx;
        let mut ids: Vec<TypeId> = self.items.keys().copied().collect();
        ids.retain(|&id| of(&gctx.get_type(id).kind));
        ids.sort_by_key(|id| id.index());
        let mut containers = HashMap::new();
        for id in ids {
            let parent = self.parents.get(&id).copied();
            let key = (parent, &gctx.get_type(id).module_context);
            containers.entry(key).or_insert_with(Vec::new).push(id);
        }
        containers.into_values().collect()
    }
}

/// Collects the enums of one literal that `items` state: each is an element
/// of the bound of the literal-only type parameter it is an argument of.
fn lone_literals<'a>(items: &'a [abi::Decl], lone: &mut HashSet<&'a str>) {
    let mut bound = |tparams: &'a [abi::TypeParam]| {
        for t in tparams {
            let Some(abi::Bound::In(elements)) = &t.bound else {
                continue;
            };
            lone.extend(elements.iter().filter_map(|e| match e {
                abi::Type::Named(r) => r.path.segments.last().map(String::as_str),
                _ => None,
            }));
        }
    };
    let mut inner = Vec::new();
    for d in items {
        match d {
            abi::Decl::Class(c) => bound(&c.tparams),
            abi::Decl::Alias(a) => bound(&a.tparams),
            abi::Decl::Namespace(n) => inner.push(&n.items),
            abi::Decl::Module(m) => inner.push(&m.items),
            abi::Decl::Enum(_) | abi::Decl::Member(_) => {}
        }
    }
    for items in inner {
        lone_literals(items, lone);
    }
}

/// The forms of the type `decl`, held as `held` and exported as `names`:
/// itself, under its own Rust name, and an alias per other public name but
/// `default`, which has no name of its own. A class binds by its own name
/// when exported under it, else by its first public name. One held as a
/// type is without its constructors and statics, which bind through its
/// JS value.
fn export_type<'d>(
    decl: &'d TypeDeclaration,
    held: Held,
    names: &[String],
) -> Vec<Cow<'d, TypeDeclaration>> {
    let mut form = Cow::Borrowed(decl);
    let value = |m: &Member| {
        matches!(
            m,
            Member::Constructor(_)
                | Member::StaticGetter(_)
                | Member::StaticSetter(_)
                | Member::StaticMethod(_)
        )
    };
    let members = match &decl.kind {
        TypeKind::Class(c) => &c.members[..],
        TypeKind::Interface(i) => &i.members[..],
        _ => &[],
    };
    if held == Held::Type && members.iter().any(value) {
        match &mut form.to_mut().kind {
            TypeKind::Class(c) => c.members.retain(|m| !value(m)),
            TypeKind::Interface(i) => i.members.retain(|m| !value(m)),
            _ => {}
        }
    }
    let own = decl.kind.name();
    if let (TypeKind::Class(c), Some(first)) = (&decl.kind, names.first()) {
        if c.js_name != *first && !names.iter().any(|n| n == own) {
            if let TypeKind::Class(c) = &mut form.to_mut().kind {
                c.js_name = first.clone();
            }
        }
    }
    let mut forms = vec![form];
    for public in names.iter().filter(|&p| p != "default" && p != own) {
        forms.push(Cow::Owned(TypeDeclaration {
            kind: TypeKind::TypeAlias(ts_gen_model::ir::TypeAliasDecl {
                name: public.clone(),
                type_params: vec![],
                target: TypeRef::ident(own.to_string()),
                from_module: None,
                body_scope: decl.scope_id,
            }),
            module_context: decl.module_context.clone(),
            doc: None,
            scope_id: decl.scope_id,
        }));
    }
    forms
}

/// The forms of the function or variable `decl` exported as `names`: one
/// per name, which it binds by, and itself where a root names one its
/// module doesn't list.
fn export_value<'d>(
    decl: Cow<'d, TypeDeclaration>,
    names: &[String],
) -> Vec<Cow<'d, TypeDeclaration>> {
    let mut forms: Vec<Cow<'d, TypeDeclaration>> = Vec::new();
    for public in names {
        let rust_name = |local: &str| {
            let name = public_rust_name(local, public);
            let taken = forms.iter().any(|d| match &d.kind {
                TypeKind::Function(f) => f.name == name,
                TypeKind::Variable(v) => v.name == name,
                _ => false,
            });
            if taken {
                ts_gen_model::util::naming::to_snake_case(public)
            } else {
                name
            }
        };
        let form = match &decl.kind {
            TypeKind::Function(f) if f.js_name != *public => Cow::Owned(TypeDeclaration {
                kind: TypeKind::Function(ts_gen_model::ir::FunctionDecl {
                    name: rust_name(&f.js_name),
                    js_name: public.clone(),
                    ..f.clone()
                }),
                ..(*decl).clone()
            }),
            TypeKind::Variable(v) if v.js_name != *public => Cow::Owned(TypeDeclaration {
                kind: TypeKind::Variable(ts_gen_model::ir::VariableDecl {
                    name: rust_name(&v.js_name),
                    js_name: public.clone(),
                    ..v.clone()
                }),
                ..(*decl).clone()
            }),
            _ => decl.clone(),
        };
        forms.push(form);
    }
    if forms.is_empty() {
        forms.push(decl);
    }
    forms
}

/// The `pub mod` name of a namespace whose own name is `own`, exported as
/// `names`: see [`Surface::mod_name`].
fn exported_mod_name(names: &[String], own: &str) -> String {
    let name = match names.iter().find(|&n| n != "default") {
        Some(first) if !names.iter().any(|n| n == own) => first,
        _ => own,
    };
    ts_gen_model::util::naming::to_snake_case(name)
}

/// The Rust name of a function or variable `local` exported as `public`.
fn public_rust_name(local: &str, public: &str) -> String {
    ts_gen_model::util::naming::to_snake_case(ts_gen_model::util::naming::rust_name(local, public))
}

fn rename_type(kind: &mut TypeKind, name: &str) {
    let own = match kind {
        TypeKind::Class(c) => &mut c.name,
        TypeKind::Interface(i) => &mut i.name,
        TypeKind::TypeAlias(a) => &mut a.name,
        TypeKind::StringEnum(e) => &mut e.name,
        TypeKind::NumericEnum(e) => &mut e.name,
        TypeKind::DiscriminatedUnion(_) | TypeKind::TsEnum(_) => {
            unreachable!("not in a model built from the IR")
        }
        TypeKind::Function(_) | TypeKind::Variable(_) | TypeKind::Namespace(_) => return,
    };
    *own = name.to_string();
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The surface `exports` select of the IR `src`, read by `f` with the
    /// forms of each declaration named, by its model name or its JS name.
    fn with<R>(src: &str, exports: &[ExportSpec], f: impl FnOnce(&Surface<'_>, &Model) -> R) -> R {
        let ir = ts_gen_abi::text::parse(src).expect("the IR parses");
        let model = super::super::model::build(&ir, &[crate::std_ir()], None, |_| {});
        let options = GenerateOptions::new().exports(exports.iter().cloned().collect());
        f(&Surface::build(&model, &ir, &options), &model)
    }

    fn module(spec: &str) -> ExportSpec {
        ExportSpec::Module(spec.to_string())
    }

    fn decl(path: &str) -> ExportSpec {
        ExportSpec::Decl(path.to_string())
    }

    /// The forms of every declaration of `model` named `name`, each as its
    /// kind and the name it binds by.
    fn forms(surface: &Surface<'_>, model: &Model, name: &str) -> Vec<String> {
        let named = |kind: &TypeKind| match kind {
            TypeKind::Function(f) => f.js_name == name,
            TypeKind::Variable(v) => v.js_name == name,
            kind => kind.name() == name,
        };
        let ids = model.gctx.iter_types().filter(|(_, d)| named(&d.kind));
        let forms = ids.flat_map(|(id, _)| surface.get(id));
        forms
            .map(|d| match &d.kind {
                TypeKind::Class(c) => format!("class {} = {}", c.name, c.js_name),
                TypeKind::Interface(i) => format!("interface {}", i.name),
                TypeKind::TypeAlias(a) => format!("type {}", a.name),
                TypeKind::Function(f) => format!("fn {} = {}", f.name, f.js_name),
                TypeKind::Variable(v) => format!("var {} = {}", v.name, v.js_name),
                TypeKind::Namespace(n) => format!("namespace {}", n.name),
                kind => format!("enum {}", kind.name()),
            })
            .collect()
    }

    #[test]
    fn signatures_reach_types_but_not_values() {
        let src = r#"ir 1;
class K { new() throws; static make(): K throws; k() throws; }
hidden() throws;
namespace NS { interface Inner {} nf() throws; }
module "m" {
  interface Opts { get o(): str; }
  type Alias = Opts;
  interface Unused {}
  type UnusedAlias = str;
  f(k: K, a: Alias, i: NS.Inner) throws;
  export { f };
}
"#;
        with(src, &[module("m")], |surface, model| {
            let emitted = |name| !forms(surface, model, name).is_empty();
            for name in ["f", "K", "Alias", "Opts", "NS", "Inner"] {
                assert!(emitted(name), "{name}");
            }
            for name in ["Unused", "UnusedAlias", "hidden", "nf"] {
                assert!(!emitted(name), "{name}");
            }
            let (id, _) = model
                .gctx
                .iter_types()
                .find(|(_, d)| d.kind.name() == "K")
                .unwrap();
            let TypeKind::Class(k) = &surface.get(id)[0].kind else {
                panic!("K is a class");
            };
            assert!(k.members.iter().all(|m| matches!(m, Member::Method(_))));
        });
    }

    #[test]
    fn declaration_roots_select_one_declaration_of_any_place() {
        let src = r#"ir 1;
interface Opts { get o(): str; }
interface Unused {}
f(o: Opts) throws;
g() throws;
namespace NS { interface Inner {} interface Other {} }
module "m" {
  connect() throws;
  other() throws;
  export { connect, other };
}
"#;
        let roots = ["f", "NS.Inner", "connect", "Nope"].map(decl);
        with(src, &roots, |surface, model| {
            let emitted = |name| !forms(surface, model, name).is_empty();
            for name in ["f", "Opts", "NS", "Inner", "connect"] {
                assert!(emitted(name), "{name}");
            }
            for name in ["Unused", "g", "Other", "other"] {
                assert!(!emitted(name), "{name}");
            }
            assert_eq!(surface.missing, ["Nope"]);
        });
        with(src, &[module("absent")], |surface, _| {
            assert_eq!(surface.missing, ["absent"]);
        });
    }

    #[test]
    fn a_type_has_an_alias_per_other_name_its_module_exports_it_under() {
        let src = r#"ir 1;
module "m" {
  interface _Foo { bar() throws; }
  class _C { new() throws; }
  class _D { new() throws; }
  export { _Foo as Foo, _Foo as Bar, _C as C1, _C, _C as C2, _D as D, _D as default };
}
"#;
        with(src, &[module("m")], |surface, model| {
            let forms = |name| forms(surface, model, name);
            assert_eq!(forms("_Foo"), ["interface _Foo", "type Foo", "type Bar"]);
            // A class binds by its own name when exported under it.
            assert_eq!(forms("_C"), ["class _C = _C", "type C1", "type C2"]);
            assert_eq!(forms("_D"), ["class _D = D", "type D"]);
        });
    }

    #[test]
    fn the_exported_of_two_types_of_one_js_name_keeps_it() {
        let src = r#"ir 1;
module "lh" {
  interface H { get x(): f64; }
  u(h: H) throws;
  @js(name = "H")
  interface H2 { get y(): f64; }
  v(h: H2) throws;
  export { u, v, H2 as H };
}
"#;
        with(src, &[module("lh")], |surface, model| {
            // The local is numbered, as a type its module doesn't export is.
            assert_eq!(forms(surface, model, "H"), ["interface H2", "interface H"]);
            let getter = |name: &str| {
                let mut found = model.gctx.iter_types().flat_map(|(id, _)| surface.get(id));
                let found = found.find(|d| d.kind.name() == name);
                match &found.expect("emitted").kind {
                    TypeKind::Interface(i) => match &i.members[..] {
                        [Member::Getter(g)] => g.js_name.clone(),
                        _ => panic!("one getter"),
                    },
                    _ => panic!("an interface"),
                }
            };
            assert_eq!((getter("H"), getter("H2")), ("y".into(), "x".into()));
        });
    }

    #[test]
    fn namespaces_take_their_module_name_from_the_export() {
        let src = r#"ir 1;
module "m" {
  make() throws;
  namespace make { helper() throws; }
  own() throws;
  namespace own { helper() throws; }
  namespace D { f() throws; }
  namespace Hidden { interface T {} }
  namespace Unused { interface T {} }
  f(t: Hidden.T) throws;
  export { make as create, own, own as other, D as default, f };
}
"#;
        with(src, &[module("m")], |surface, model| {
            let id = |name| {
                let named = |d: &TypeDeclaration| matches!(&d.kind, TypeKind::Namespace(n) if n.name == name);
                let found = model.gctx.iter_types().find(|(_, d)| named(d));
                found.expect("a namespace").0
            };
            assert_eq!(surface.mod_name(id("make"), "make"), "create");
            assert_eq!(surface.js_name(id("make"), "make"), "create");
            assert_eq!(surface.mod_name(id("own"), "own"), "own");
            assert_eq!(surface.names(id("own")), ["own", "other"]);
            // `default` is no name of its own, and a namespace only a
            // signature reaches has no public name.
            assert_eq!(surface.mod_name(id("D"), "D"), "d");
            assert_eq!(surface.mod_name(id("Hidden"), "Hidden"), "hidden");
            assert!(surface.get(id("Unused")).is_empty());
        });
    }

    #[test]
    fn values_are_emitted_under_each_public_name() {
        let src = r#"ir 1;
module "m" {
  _helper() throws;
  export { _helper as a, _helper as b, _helper as default };
}
"#;
        with(src, &[module("m")], |surface, model| {
            assert_eq!(
                forms(surface, model, "_helper"),
                ["fn a = a", "fn b = b", "fn helper = default"]
            );
        });
    }

    #[test]
    fn a_value_bound_through_a_type_is_held_with_it_whole() {
        let src = r#"ir 1;
enum Level: i32 {
  Low = 0;
  static parse(s: str): Level throws;
}
interface Made {
  @js(new = Make)
  new(n: f64) throws;
  get n(): f64;
}
module "m" {
  f(l: Level, m: Made) throws;
  export { f };
}
"#;
        with(src, &[], |surface, model| {
            assert_eq!(forms(surface, model, "parse"), ["fn parse = parse"]);
            assert_eq!(forms(surface, model, "Make"), ["var make = Make"]);
        });
        with(src, &[module("m")], |surface, model| {
            assert_eq!(forms(surface, model, "Level"), ["enum Level"]);
            assert_eq!(forms(surface, model, "Made"), ["interface Made"]);
            assert!(forms(surface, model, "parse").is_empty());
            assert!(forms(surface, model, "Make").is_empty());
        });
    }
    #[test]
    fn a_lone_literals_enum_is_emitted_where_it_is_read() {
        let src = r#"ir 1;
interface Box_<U in ("hour" | "week", Hour, Wide)> { get largest(): U?; }
g(b: Box_<Hour>, d: Day) throws;
enum Hour { @js("hour") Hour; }
enum Day { @js("day") Day; }
enum Wide { @js("day") Day; @js("week") Week; }
"#;
        let emitted = |mono: bool| {
            let ir = ts_gen_abi::text::parse(src).expect("the IR parses");
            let model = super::super::model::build(&ir, &[crate::std_ir()], None, |_| {});
            let options = GenerateOptions::new().experimental_generic_mono(mono);
            let surface = Surface::build(&model, &ir, &options);
            ["Hour", "Day", "Wide"].map(|name| !forms(&surface, &model, name).is_empty())
        };
        // Erased, the parameter it instantiates reads as a string. An
        // enum of one member that the source declares is read as itself.
        assert_eq!(emitted(false), [false, true, true]);
        assert_eq!(emitted(true), [true, true, true]);
    }
}
