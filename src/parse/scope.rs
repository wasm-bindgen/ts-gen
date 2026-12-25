//! TypeScript type scope tracking with arena-based ownership.
//!
//! Each scope maps type names to one of two bindings:
//!
//! * [`Binding::Declared`] — a real type declaration, addressable by
//!   `TypeId` in the global type arena.
//! * [`Binding::TypeParam`] — an in-scope generic type parameter (e.g.
//!   the `T` inside `interface Box<T> { ... }` or `method<T>(...)`).
//!   These have no `TypeId` because there is no declaration to point
//!   at; the binding is purely a scope-chain marker that says "this
//!   name resolves to a generic, not a declared type".
//!
//! Scopes form a tree via parent links, mirroring TypeScript's own
//! lexical type-scope model: every type-parameter-bearing construct
//! (class, interface, type alias, method, function) introduces its
//! own child scope where its parameters are visible.
//!
//! Scopes are stored in a flat arena (`ScopeArena`) and referenced by
//! well-typed `ScopeId` indices.
//!
//! Two resolution APIs are provided:
//!
//! * [`ScopeArena::resolve`] returns `Option<TypeId>` — only declared
//!   types resolve. Most callers (codegen typemap, namespace
//!   traversal, import resolution) use this since they care only
//!   about declarations they can lower to Rust.
//! * [`ScopeArena::resolve_binding`] returns `Option<Binding>` —
//!   distinguishes declared types from in-scope type parameters. Used
//!   by the type-conversion pipeline and by codegen sites that need
//!   to emit a bare ident for a generic parameter rather than chasing
//!   it through a declaration table.

use std::collections::HashMap;

use crate::context::TypeId;
use crate::util::diagnostics::FileId;

/// Index into a `ScopeArena`. Lightweight, Copy, and well-typed.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ScopeId(pub(crate) u32);

impl ScopeId {
    /// Placeholder scope id for IR nodes constructed in unit tests
    /// that don't exercise scope-driven resolution. Real parse paths
    /// always create proper child scopes via [`ScopeArena::create_child`].
    pub const DUMMY: ScopeId = ScopeId(0);
}

/// What a name in a scope resolves to.
///
/// Type parameters carry no payload because they have no global
/// declaration — the *binding's existence* in the scope is the entire
/// signal: "this name is a type parameter introduced by an enclosing
/// generic declaration."
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Binding {
    /// A real type declaration in the global arena.
    Declared(TypeId),
    /// An in-scope generic type parameter.
    TypeParam,
    /// A type parameter constrained to a primitive (`Key extends string`),
    /// which has no Rust generic form and reads as the primitive itself.
    Erased(Erasure),
}

/// The primitive a constrained type parameter erases to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Erasure {
    String,
    Number,
    Boolean,
    BigInt,
}

impl Erasure {
    pub fn type_ref(self) -> crate::ir::TypeRef {
        use crate::ir::TypeRef;
        match self {
            Erasure::String => TypeRef::String,
            Erasure::Number => TypeRef::Number,
            Erasure::Boolean => TypeRef::Boolean,
            Erasure::BigInt => TypeRef::BigInt,
        }
    }
}

/// A single level of type scope.
#[derive(Clone, Debug)]
pub struct TypeScope {
    /// Optional parent scope — resolution walks up the chain.
    pub parent: Option<ScopeId>,
    /// For a `declare module` block, the module's exports, shared by every
    /// block of the module, which a name resolves in after the block's own
    /// locals and before its parent, as in TypeScript.
    pub exports: Option<ScopeId>,
    /// For a file's scope, the file, which every scope declared in it
    /// reaches through its parents.
    pub file: Option<FileId>,
    /// Types defined or imported in this scope: name → binding.
    names: HashMap<String, Binding>,
    /// Namespaces declared in this scope: name → member scope. Kept apart
    /// from `names` because TS merges a namespace with a same-named class,
    /// function or interface, which stays the name's type.
    namespaces: HashMap<String, ScopeId>,
}

impl TypeScope {
    fn new(parent: Option<ScopeId>) -> Self {
        Self {
            parent,
            exports: None,
            file: None,
            names: HashMap::new(),
            namespaces: HashMap::new(),
        }
    }

    /// The member scope of a namespace declared in this scope only.
    pub fn namespace(&self, name: &str) -> Option<ScopeId> {
        self.namespaces.get(name).copied()
    }

    /// Insert a declared-type binding into this scope.
    pub fn insert(&mut self, name: String, type_id: TypeId) {
        self.names.insert(name, Binding::Declared(type_id));
    }

    /// Insert a type-parameter binding into this scope.
    pub fn insert_type_param(&mut self, name: String) {
        self.names.insert(name, Binding::TypeParam);
    }

    /// Bind a type parameter that reads as a primitive.
    pub fn insert_erased_type_param(&mut self, name: String, erasure: Erasure) {
        self.names.insert(name, Binding::Erased(erasure));
    }

    /// Look up a declared-type binding in this scope only (not parent
    /// scopes). Returns `None` for type-parameter bindings.
    pub fn get(&self, name: &str) -> Option<TypeId> {
        match self.names.get(name)? {
            Binding::Declared(id) => Some(*id),
            Binding::TypeParam | Binding::Erased(_) => None,
        }
    }

    /// Look up any binding in this scope only (not parent scopes).
    pub fn get_binding(&self, name: &str) -> Option<Binding> {
        self.names.get(name).copied()
    }
}

/// Arena that owns all scopes. Scopes are created via `create_root` and
/// `create_child`, and referenced by `ScopeId`.
#[derive(Clone, Debug)]
pub struct ScopeArena {
    scopes: Vec<TypeScope>,
    erased_positions: HashMap<ScopeId, Vec<usize>>,
    /// The bound of each erased type parameter, by its scope and name: an
    /// indexed access by one reads at the bound's keys.
    erased_bounds: HashMap<(ScopeId, String), crate::ir::TypeRef>,
    /// Members tagged `@tw-nullish`, by their scope (a callable's body
    /// scope, a property's declaration's) and JS name, so `--annotate` can
    /// carry the tag from a side file.
    nullish: std::collections::HashSet<(ScopeId, String)>,
    /// Instance methods keyed by a well-known symbol (`[Symbol.iterator]`),
    /// by the scope their declaration is declared in and its name. Only the
    /// IR producer reads them.
    symbol_members: HashMap<(ScopeId, String), Vec<crate::ir::Member>>,
    /// The parameters typed by exactly an erased `keyof` type parameter of
    /// their own signature, by its scope and their position. Only the IR
    /// producer reads them.
    key_params: HashMap<(ScopeId, usize), String>,
    /// The type as written of each parameter that indexes by such a type
    /// parameter, and of the result at `usize::MAX`, which evaluation
    /// replaces. Only the IR producer reads them.
    keyed: HashMap<(ScopeId, usize), crate::ir::TypeRef>,
    /// The doc of each `declare module` block, by its specifier and in
    /// source order, for what it states of the module
    /// ([`crate::parse::docs::Stated`]). Only the IR producer reads them.
    module_docs: indexmap::IndexMap<String, Vec<Option<String>>>,
    /// The names in the paths of the `typeof` type queries of every file
    /// parsed, each of which may be a variable the query reads as a
    /// value. Only the IR producer reads them.
    queried: std::collections::HashSet<String>,
    /// The names that each name is imported, exported or aliased as, in
    /// any file: a query of one of them names it. Only the IR producer
    /// reads them.
    aliases: HashMap<String, Vec<String>>,
    /// The scope each statement is populated in, by its file's scope and
    /// where it starts: what its names resolve from ([`crate::parse::maps`]).
    statements: HashMap<(ScopeId, u32), ScopeId>,
}

impl ScopeArena {
    pub fn new() -> Self {
        Self {
            scopes: Vec::new(),
            erased_positions: HashMap::new(),
            erased_bounds: HashMap::new(),
            nullish: Default::default(),
            symbol_members: HashMap::new(),
            key_params: HashMap::new(),
            keyed: HashMap::new(),
            module_docs: Default::default(),
            queried: Default::default(),
            aliases: HashMap::new(),
            statements: HashMap::new(),
        }
    }

    pub fn add_module_doc(&mut self, specifier: &str, doc: Option<String>) {
        self.module_docs
            .entry(specifier.to_string())
            .or_default()
            .push(doc);
    }

    /// Each specifier with `declare module` blocks, in source order.
    pub fn module_specifiers(&self) -> impl Iterator<Item = &str> {
        self.module_docs.keys().map(String::as_str)
    }

    /// The doc of the first `declare module` block of `specifier`.
    pub fn module_doc_mut(&mut self, specifier: &str) -> Option<&mut Option<String>> {
        self.module_docs.get_mut(specifier)?.first_mut()
    }

    /// The doc of each `declare module` block of `specifier`.
    pub fn module_docs(&self, specifier: &str) -> &[Option<String>] {
        self.module_docs.get(specifier).map_or(&[], Vec::as_slice)
    }

    pub(crate) fn note_queried(&mut self, path: impl IntoIterator<Item = String>) {
        self.queried.extend(path);
    }

    /// Notes `alias` as another name of each of `names`, which a
    /// declaration of it gives them: the segments of the path it aliases.
    pub(crate) fn note_alias(&mut self, alias: &str, names: impl IntoIterator<Item = String>) {
        for name in names.into_iter().filter(|name| name != alias) {
            let aliases = self.aliases.entry(name).or_default();
            if !aliases.iter().any(|a| a == alias) {
                aliases.push(alias.to_string());
            }
        }
    }

    /// The names a file imports, exports or aliases as `alias`.
    pub(crate) fn aliased(&self, alias: &str) -> Vec<&String> {
        let named = |(_, aliases): &(&String, &Vec<String>)| aliases.iter().any(|a| a == alias);
        self.aliases
            .iter()
            .filter(named)
            .map(|(name, _)| name)
            .collect()
    }

    /// Notes that the statement starting at `start`, in the file whose
    /// scope is `file`, is populated in `scope`.
    pub(crate) fn note_statement(&mut self, file: ScopeId, start: u32, scope: ScopeId) {
        self.statements.insert((file, start), scope);
    }

    /// The scope the statement starting at `start`, in the file whose
    /// scope is `file`, is populated in, if it is.
    pub(crate) fn statement(&self, file: ScopeId, start: u32) -> Option<ScopeId> {
        self.statements.get(&(file, start)).copied()
    }

    /// Takes the queries and the aliases of `other` as its own, as a side
    /// file's are the inputs' too.
    pub(crate) fn note_queries_of(&mut self, other: &ScopeArena) {
        self.queried.extend(other.queried.iter().cloned());
        for (name, aliases) in &other.aliases {
            for alias in aliases {
                self.note_alias(alias, [name.clone()]);
            }
        }
    }

    /// Whether a `typeof` type query names `name`, in any scope, by its
    /// own name or by one it is aliased as, through any number of aliases.
    pub(crate) fn is_queried(&self, name: &str) -> bool {
        let mut seen = vec![name];
        let mut at = 0;
        while let Some(&name) = seen.get(at) {
            if self.queried.contains(name) {
                return true;
            }
            for alias in self.aliases.get(name).into_iter().flatten() {
                if !seen.contains(&alias.as_str()) {
                    seen.push(alias);
                }
            }
            at += 1;
        }
        false
    }

    /// Whether `name` is an erased `keyof` type parameter that `scope`
    /// itself declares.
    pub fn is_key(&self, scope: ScopeId, name: &str) -> bool {
        matches!(
            self.erased_bound(scope, name),
            Some((owner, crate::ir::TypeRef::KeyOf(_))) if owner == scope
        )
    }

    pub fn note_key_param(&mut self, scope: ScopeId, position: usize, name: String) {
        self.key_params.insert((scope, position), name);
    }

    pub fn key_param(&self, scope: ScopeId, position: usize) -> Option<&String> {
        self.key_params.get(&(scope, position))
    }

    pub fn note_keyed(&mut self, scope: ScopeId, position: usize, ty: crate::ir::TypeRef) {
        self.keyed.insert((scope, position), ty);
    }

    pub fn keyed(&self, scope: ScopeId, position: usize) -> Option<&crate::ir::TypeRef> {
        self.keyed.get(&(scope, position))
    }

    /// The scope binding `name`, from `scope` outwards.
    pub fn binding_owner(&self, scope: ScopeId, name: &str) -> Option<ScopeId> {
        self.chain(scope)
            .into_iter()
            .find(|&s| self.get(s).get_binding(name).is_some())
    }

    /// Whether `ty` indexes by a key parameter of `scope`.
    pub fn indexes_by_key(&self, scope: ScopeId, ty: &crate::ir::TypeRef) -> bool {
        use crate::ir::TypeRef;
        let any = |ts: &mut dyn Iterator<Item = &TypeRef>| {
            let mut found = false;
            for t in ts {
                found |= self.indexes_by_key(scope, t);
            }
            found
        };
        match ty {
            TypeRef::IndexedAccess(o, i) => {
                let key = matches!(&**i, TypeRef::Reference { segments, generic_args }
                    if generic_args.is_empty()
                        && matches!(&segments[..], [k] if self.is_key(scope, k)));
                key || self.indexes_by_key(scope, o)
            }
            TypeRef::Reference { generic_args, .. } => any(&mut generic_args.iter()),
            TypeRef::Array(e) => self.indexes_by_key(scope, e),
            TypeRef::Union(u) => any(&mut u.members().iter()),
            TypeRef::Intersection(v) | TypeRef::Tuple(v) => any(&mut v.iter()),
            TypeRef::Function(sig) => {
                any(&mut sig.params.iter().map(|p| &p.type_ref))
                    || self.indexes_by_key(scope, &sig.return_type)
            }
            _ => false,
        }
    }

    /// Record symbol-keyed members of the declaration `owner` whose body
    /// scope is `body`.
    pub fn add_symbol_members(
        &mut self,
        body: ScopeId,
        owner: &str,
        members: Vec<crate::ir::Member>,
    ) {
        let Some(declared) = self.get(body).parent else {
            return;
        };
        self.symbol_members
            .entry((declared, owner.to_string()))
            .or_default()
            .extend(members);
    }

    /// The symbol-keyed members of every block declaring a type named
    /// `owner`, with the scope each block is declared in.
    pub fn symbol_members(
        &self,
        owner: &str,
    ) -> impl Iterator<Item = (ScopeId, &crate::ir::Member)> + '_ {
        let owner = owner.to_string();
        self.symbol_members
            .iter()
            .filter(move |((_, n), _)| *n == owner)
            .flat_map(|((s, _), ms)| ms.iter().map(move |m| (*s, m)))
    }

    /// Every symbol-keyed member, with the name of the declaration it is
    /// a member of.
    pub fn symbol_members_by_owner(&self) -> impl Iterator<Item = (&str, &crate::ir::Member)> + '_ {
        self.symbol_members
            .iter()
            .flat_map(|((_, owner), ms)| ms.iter().map(move |m| (owner.as_str(), m)))
    }

    /// Every symbol-keyed member, to state on it what its declaration
    /// doesn't.
    pub fn symbol_members_mut(&mut self) -> impl Iterator<Item = &mut crate::ir::Member> + '_ {
        self.symbol_members.values_mut().flatten()
    }

    pub fn mark_nullish(&mut self, scope: ScopeId, name: &str) {
        self.nullish.insert((scope, name.to_string()));
    }

    pub fn is_nullish(&self, scope: ScopeId, name: &str) -> bool {
        self.nullish.contains(&(scope, name.to_string()))
    }

    /// Create a root scope (no parent).
    pub fn create_root(&mut self) -> ScopeId {
        let id = ScopeId(self.scopes.len() as u32);
        self.scopes.push(TypeScope::new(None));
        id
    }

    /// Create a child scope with the given parent.
    pub fn create_child(&mut self, parent: ScopeId) -> ScopeId {
        let id = ScopeId(self.scopes.len() as u32);
        self.scopes.push(TypeScope::new(Some(parent)));
        id
    }

    /// Get a reference to a scope by id.
    pub fn get(&self, id: ScopeId) -> &TypeScope {
        &self.scopes[id.0 as usize]
    }

    /// Get a mutable reference to a scope by id.
    pub fn get_mut(&mut self, id: ScopeId) -> &mut TypeScope {
        &mut self.scopes[id.0 as usize]
    }

    /// Insert a declared-type binding into the given scope.
    pub fn insert(&mut self, scope: ScopeId, name: String, type_id: TypeId) {
        self.get_mut(scope).insert(name, type_id);
    }

    /// Point every binding of a key of `to` at its value instead.
    pub fn rebind(&mut self, to: &HashMap<TypeId, TypeId>) {
        for scope in &mut self.scopes {
            for binding in scope.names.values_mut() {
                if let Binding::Declared(id) = binding {
                    if let Some(&target) = to.get(id) {
                        *id = target;
                    }
                }
            }
        }
    }

    /// Insert a type-parameter binding into the given scope.
    pub fn insert_type_param(&mut self, scope: ScopeId, name: String) {
        self.get_mut(scope).insert_type_param(name);
    }

    /// Declare a namespace in `scope` whose members live in `members`.
    pub fn insert_namespace(&mut self, scope: ScopeId, name: String, members: ScopeId) {
        self.get_mut(scope).namespaces.insert(name, members);
    }

    /// Resolve a namespace name to its member scope by walking up the
    /// scope chain.
    pub fn resolve_namespace(&self, scope: ScopeId, name: &str) -> Option<ScopeId> {
        let s = self.get(scope);
        s.namespace(name)
            .or_else(|| s.exports.and_then(|e| self.get(e).namespace(name)))
            .or_else(|| s.parent.and_then(|p| self.resolve_namespace(p, name)))
    }

    /// The file `scope` is declared in. The global scope and the built-in
    /// types belong to no file.
    pub fn file_of(&self, scope: ScopeId) -> Option<FileId> {
        self.file_scope(scope).and_then(|s| self.get(s).file)
    }

    /// The scope of the file `scope` is declared in: `scope` itself for a
    /// file's scope, else the nearest ancestor that is one. A `declare
    /// module` block's shared exports hang off the global scope, so they
    /// belong to no file.
    pub fn file_scope(&self, scope: ScopeId) -> Option<ScopeId> {
        let mut at = Some(scope);
        while let Some(id) = at {
            let s = self.get(id);
            if s.file.is_some() {
                return Some(id);
            }
            at = s.parent;
        }
        None
    }

    /// The scopes a name used in `scope` resolves through, innermost first.
    pub fn chain(&self, scope: ScopeId) -> Vec<ScopeId> {
        let mut chain = Vec::new();
        let mut at = Some(scope);
        while let Some(id) = at {
            chain.push(id);
            let s = self.get(id);
            chain.extend(s.exports);
            at = s.parent;
        }
        chain
    }

    /// Bind an erased type parameter and remember its position in the
    /// declaration's parameter list, so references with explicit
    /// arguments can drop the argument at that position.
    pub fn insert_erased_type_param(
        &mut self,
        scope: ScopeId,
        name: String,
        erasure: Erasure,
        position: usize,
    ) {
        self.get_mut(scope).insert_erased_type_param(name, erasure);
        self.erased_positions
            .entry(scope)
            .or_default()
            .push(position);
    }

    /// The bound of the erased type parameter `name` visible from `scope`,
    /// and the scope declaring it.
    pub fn erased_bound(
        &self,
        scope: ScopeId,
        name: &str,
    ) -> Option<(ScopeId, &crate::ir::TypeRef)> {
        let owner = self
            .chain(scope)
            .into_iter()
            .find(|&s| self.get(s).get_binding(name).is_some())?;
        Some((owner, self.erased_bounds.get(&(owner, name.to_string()))?))
    }

    /// The `keyof` bounds of the erased type parameters `scope` declares.
    pub fn key_bounds(&self, scope: ScopeId) -> impl Iterator<Item = &crate::ir::TypeRef> {
        let bounds = self.erased_bounds.iter();
        let declared = bounds.filter(move |((owner, _), _)| *owner == scope);
        let bounds = declared.map(|(_, bound)| bound);
        bounds.filter(|bound| matches!(bound, crate::ir::TypeRef::KeyOf(_)))
    }

    /// Bind `type_params` in `scope`. Parameters that erase to a primitive
    /// (see [`crate::ir::TypeParam::erasure`]) are bound as that primitive
    /// and removed from the list, so the owning declaration is emitted
    /// without them.
    pub fn bind_type_params(
        &mut self,
        scope: ScopeId,
        type_params: &mut Vec<crate::ir::TypeParam>,
    ) {
        self.bind_type_params_keeping(scope, type_params, |_| false);
    }

    /// [`Self::bind_type_params`], binding the parameters `live` selects
    /// as type parameters even when they would erase.
    pub fn bind_type_params_keeping(
        &mut self,
        scope: ScopeId,
        type_params: &mut Vec<crate::ir::TypeParam>,
        live: impl Fn(&crate::ir::TypeParam) -> bool,
    ) {
        let mut position = 0;
        type_params.retain(|tp| {
            let keep = match tp.erasure().filter(|_| !live(tp)) {
                Some(erasure) => {
                    self.insert_erased_type_param(scope, tp.name.clone(), erasure, position);
                    self.erased_bounds
                        .insert((scope, tp.name.clone()), tp.constraint.clone().unwrap());
                    false
                }
                None => {
                    self.insert_type_param(scope, tp.name.clone());
                    true
                }
            };
            position += 1;
            keep
        });
    }

    /// Erase the parameters [`Self::bind_type_params_keeping`] kept that
    /// would otherwise erase, as [`Self::bind_type_params`] does.
    pub fn erase_kept(&mut self, scope: ScopeId, type_params: &mut Vec<crate::ir::TypeParam>) {
        let erased = self.erased_positions(scope).to_vec();
        let mut original = (0..).filter(|i| !erased.contains(i));
        type_params.retain(|tp| {
            let position = original.next().unwrap();
            match tp.erasure() {
                Some(erasure) => {
                    self.insert_erased_type_param(scope, tp.name.clone(), erasure, position);
                    self.erased_bounds
                        .insert((scope, tp.name.clone()), tp.constraint.clone().unwrap());
                    false
                }
                None => true,
            }
        });
        if let Some(positions) = self.erased_positions.get_mut(&scope) {
            positions.sort();
        }
    }

    /// Positions (in declaration order) of the type parameters of the
    /// declaration owning `body_scope` that erased to primitives.
    pub fn erased_positions(&self, body_scope: ScopeId) -> &[usize] {
        self.erased_positions
            .get(&body_scope)
            .map_or(&[], |v| v.as_slice())
    }

    /// Resolve a simple name to a declared `TypeId` by walking up the
    /// scope chain. Type-parameter bindings *shadow* declarations: if
    /// the closest binding is a type parameter, this returns `None`
    /// (the caller must use [`Self::resolve_binding`] to detect the
    /// type-param case). This matches TypeScript's lexical resolution
    /// — a method's `<T>` shadows an outer `type T = ...`.
    pub fn resolve(&self, scope: ScopeId, name: &str) -> Option<TypeId> {
        match self.resolve_binding(scope, name)? {
            Binding::Declared(id) => Some(id),
            Binding::TypeParam | Binding::Erased(_) => None,
        }
    }

    /// Resolve a simple name to a [`Binding`] by walking up the scope
    /// chain. Returns the *closest* binding — a method's type
    /// parameter shadows an outer declaration with the same name.
    pub fn resolve_binding(&self, scope: ScopeId, name: &str) -> Option<Binding> {
        let s = self.get(scope);
        if let Some(b) = s.get_binding(name) {
            return Some(b);
        }
        if let Some(b) = s.exports.and_then(|e| self.get(e).get_binding(name)) {
            return Some(b);
        }
        if let Some(parent) = s.parent {
            return self.resolve_binding(parent, name);
        }
        None
    }
}

impl Default for ScopeArena {
    fn default() -> Self {
        Self::new()
    }
}

/// An unresolved import that needs to be resolved during import resolution.
/// Stored in a side table on GlobalContext, not in the scope.
#[derive(Clone, Debug)]
pub struct PendingImport {
    /// The scope that contains this import.
    pub scope: ScopeId,
    /// The local name in the importing scope.
    pub local_name: String,
    /// The module specifier from the import statement.
    pub from_module: String,
    /// The original name in the source module.
    pub original_name: String,
}

/// An `import N = A.B` of an entity, bound once every name is collected.
/// Stored in a side table on GlobalContext, not in the scope.
#[derive(Clone, Debug)]
pub struct PendingAlias {
    /// The scope that contains this alias.
    pub scope: ScopeId,
    /// The local name in that scope.
    pub local_name: String,
    /// The dotted path of the entity, as the scope reads it.
    pub path: String,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::context::GlobalContext;

    fn make_iface_decl(name: &str, scope: ScopeId) -> crate::ir::TypeDeclaration {
        crate::ir::TypeDeclaration {
            kind: crate::ir::TypeKind::Interface(crate::ir::InterfaceDecl {
                construct: Vec::new(),
                call: Vec::new(),
                name: name.to_string(),
                js_name: name.to_string(),
                type_params: vec![],
                extends: vec![],
                members: vec![],
                classification: crate::ir::InterfaceClassification::ClassLike,
                body_scope: scope,
            }),
            module_context: crate::ir::ModuleContext::Global,
            doc: None,
            scope_id: scope,
        }
    }

    #[test]
    fn test_basic_resolution() {
        let mut gctx = GlobalContext::new();
        let root = gctx.create_root_scope();
        let type_id = gctx.insert_type(make_iface_decl("Foo", root));
        gctx.scopes.insert(root, "Foo".to_string(), type_id);

        assert!(gctx.scopes.resolve(root, "Foo").is_some());
        assert!(gctx.scopes.resolve(root, "Bar").is_none());
    }

    #[test]
    fn test_child_scope_shadows_parent() {
        let mut gctx = GlobalContext::new();
        let parent = gctx.create_root_scope();
        let child = gctx.scopes.create_child(parent);

        let id_a = gctx.insert_type(make_iface_decl("Foo", parent));
        let id_b = gctx.insert_type(make_iface_decl("Foo", child));

        gctx.scopes.insert(parent, "Foo".to_string(), id_a);
        gctx.scopes.insert(child, "Foo".to_string(), id_b);

        assert_eq!(gctx.scopes.resolve(child, "Foo"), Some(id_b));
        assert_eq!(gctx.scopes.resolve(parent, "Foo"), Some(id_a));
    }

    #[test]
    fn test_child_inherits_parent() {
        let mut gctx = GlobalContext::new();
        let parent = gctx.create_root_scope();
        let child = gctx.scopes.create_child(parent);

        let id = gctx.insert_type(make_iface_decl("Foo", parent));
        gctx.scopes.insert(parent, "Foo".to_string(), id);

        assert_eq!(gctx.scopes.resolve(child, "Foo"), Some(id));
    }

    #[test]
    fn file_scope_is_the_nearest_scope_with_a_file() {
        let mut gctx = GlobalContext::new();
        let global = gctx.create_root_scope();
        let file = gctx.scopes.create_child(global);
        let block = gctx.scopes.create_child(file);
        let nested = gctx.scopes.create_child(block);
        let id = gctx
            .diagnostics
            .set_file(std::path::Path::new("a.d.ts"), "");
        gctx.scopes.get_mut(file).file = Some(id);

        for scope in [file, block, nested] {
            assert_eq!(gctx.scopes.file_scope(scope), Some(file));
            assert_eq!(gctx.scopes.file_of(scope), Some(id));
        }
        assert_eq!(gctx.scopes.file_scope(global), None);
    }

    /// Type-parameter bindings shadow outer declarations: the closest
    /// `T` wins, mirroring TypeScript's lexical type-scope rules.
    #[test]
    fn test_type_param_shadows_outer_declaration() {
        let mut gctx = GlobalContext::new();
        let parent = gctx.create_root_scope();
        let child = gctx.scopes.create_child(parent);

        // Outer `type T = ...`
        let id = gctx.insert_type(make_iface_decl("T", parent));
        gctx.scopes.insert(parent, "T".to_string(), id);
        // Inner method-scope `<T>` parameter
        gctx.scopes.insert_type_param(child, "T".to_string());

        // From the child, T resolves to the type parameter binding.
        assert_eq!(
            gctx.scopes.resolve_binding(child, "T"),
            Some(Binding::TypeParam),
        );
        // The declared-type API filters TypeParam out — the caller must
        // detect that case via `resolve_binding`.
        assert_eq!(gctx.scopes.resolve(child, "T"), None);

        // From the parent, T still resolves to the outer declaration.
        assert_eq!(gctx.scopes.resolve(parent, "T"), Some(id));
    }
}
