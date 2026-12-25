//! Parser orchestration: parse `.d.ts` files into IR.

pub mod annotate;
pub mod attr;
pub(crate) mod builtins;
pub mod classify;
pub mod ctx;
pub mod docs;
mod enums;
mod erased_args;
pub(crate) mod eval;
pub mod first_pass;
pub mod literal_union;
pub(crate) mod maps;
pub mod members;
pub mod merge;
pub mod resolve;
pub mod scope;
pub mod types;

use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use oxc_allocator::Allocator;
use oxc_parser::Parser;
use oxc_span::SourceType;

use crate::context::GlobalContext;
use crate::ir::Module;
use crate::parse::scope::ScopeId;

/// Parse one or more `.d.ts` files and produce a `Module` + `GlobalContext`.
pub fn parse_dts_files(
    paths: &[impl AsRef<Path>],
    lib_name: Option<&str>,
) -> Result<(Module, GlobalContext)> {
    let mut gctx = GlobalContext::new();
    let mut module = Module::new(&mut gctx);
    let global = module.global_scope;

    // Track which files we've already parsed to avoid cycles, each with
    // the scope an import of it binds from
    let mut parsed_files: std::collections::HashMap<PathBuf, ScopeId> =
        std::collections::HashMap::new();
    // All file scopes (including deps) for import resolution
    let mut all_file_scopes = Vec::new();
    // Map scope → source file parent directory (for relative import resolution)
    let mut scope_dirs: std::collections::HashMap<ScopeId, PathBuf> =
        std::collections::HashMap::new();

    for path in paths {
        let path = path.as_ref();
        let canonical = path.canonicalize().unwrap_or_else(|_| path.to_path_buf());

        let source = std::fs::read_to_string(path)
            .with_context(|| format!("Failed to read {}", path.display()))?;

        let file_scope = gctx.create_child_scope(global);
        parsed_files.insert(canonical.clone(), file_scope);
        all_file_scopes.push(file_scope);
        if let Some(parent) = path.parent() {
            scope_dirs.insert(file_scope, parent.to_path_buf());
        }
        let parsed = parse_single_file(&source, path, lib_name, &mut gctx, file_scope)?;
        module.add_file(canonical, file_scope, parsed);
    }

    // Resolve imports: parse dependency files for scope resolution. An
    // import may name an alias, and an alias what is imported.
    bind_aliases(&mut gctx);
    resolve_imports(
        &mut gctx,
        global,
        &mut all_file_scopes,
        &mut scope_dirs,
        &mut parsed_files,
        lib_name,
    )?;
    bind_aliases(&mut gctx);
    bind_constructor_vars(&mut gctx, &mut module);
    classify::function_interfaces(&mut gctx, &module.types);
    enums::evaluate_ts_enums(&mut gctx, &mut module.types);
    erased_args::drop_erased_args(&mut gctx);
    classify::optional_methods_as_properties(&mut gctx);
    eval::evaluate_types(&mut gctx, &mut module);
    classify::literal_fields_optional(&mut gctx);

    Ok((module, gctx))
}

/// Parse a single `.d.ts` source string into a `Module` + `GlobalContext`.
pub fn parse_single_source(
    source: &str,
    lib_name: Option<&str>,
) -> Result<(Module, GlobalContext)> {
    let mut gctx = GlobalContext::new();
    let mut module = Module::new(&mut gctx);
    let file_scope = gctx.create_child_scope(module.global_scope);
    let path = Path::new("<input>");
    let parsed = parse_single_file(source, path, lib_name, &mut gctx, file_scope)?;
    module.add_file(path.to_path_buf(), file_scope, parsed);
    bind_aliases(&mut gctx);
    bind_constructor_vars(&mut gctx, &mut module);
    classify::function_interfaces(&mut gctx, &module.types);
    enums::evaluate_ts_enums(&mut gctx, &mut module.types);
    erased_args::drop_erased_args(&mut gctx);
    classify::optional_methods_as_properties(&mut gctx);
    eval::evaluate_types(&mut gctx, &mut module);
    classify::literal_fields_optional(&mut gctx);
    Ok((module, gctx))
}

impl Module {
    fn add_file(&mut self, path: PathBuf, file_scope: ScopeId, parsed: ParsedFile) {
        self.types.retain(|id| !parsed.dropped.contains(id));
        for id in parsed.types {
            if !self.types.contains(&id) {
                self.types.push(id);
            }
        }
        self.file_scopes.push(file_scope);
        if let Some(globals) = parsed.globals {
            self.file_roots
                .push((path, crate::ir::Root { exports: globals }));
        }
        for (specifier, scope) in parsed.modules {
            let root = crate::ir::Root { exports: scope };
            if !self.module_roots.contains(&(specifier.clone(), root)) {
                self.module_roots.push((specifier, root));
            }
        }
    }
}

/// What parsing one file adds: its declarations, the earlier declarations
/// they absorbed, the key of the export map of the globals it declares,
/// and the modules it declares by specifier.
struct ParsedFile {
    types: Vec<crate::context::TypeId>,
    dropped: std::collections::HashSet<crate::context::TypeId>,
    globals: Option<ScopeId>,
    modules: Vec<(String, ScopeId)>,
}

fn parse_single_file(
    source: &str,
    path: &Path,
    lib_name: Option<&str>,
    gctx: &mut GlobalContext,
    file_scope: ScopeId,
) -> Result<ParsedFile> {
    let allocator = Allocator::default();
    let source_type = SourceType::d_ts();

    let file = gctx.diagnostics.set_file(path, source);
    gctx.scopes.get_mut(file_scope).file = Some(file);

    let parser_return = Parser::new(&allocator, source, source_type).parse();

    for error in parser_return.diagnostics.iter() {
        let message = format!("Parse error: {}", error.message);
        let help = error.help.as_ref().map(|h| h.to_string());
        let label = error
            .labels
            .iter()
            .find(|l| l.primary())
            .or_else(|| error.labels.first());
        match label {
            Some(label) => gctx.diagnostics.warn_span(
                message,
                label.offset(),
                label.offset() + label.len(),
                label.label().map(str::to_string),
                help,
            ),
            None => {
                let help = help.map_or(String::new(), |h| format!(" (help: {h})"));
                gctx.warn(format!("{}: {message}{help}", path.display()))
            }
        }
    }
    if parser_return.fatal_error {
        gctx.diagnostics.error(format!(
            "Internal OXC parse error: {} could not be parsed, no bindings were generated for it",
            path.display()
        ));
    }

    let program = &parser_return.program;
    types::note_type_queries(program, &mut gctx.scopes);
    let doc_comments = docs::DocComments::new(&program.comments, source);
    for tag in doc_comments.removed_tags() {
        let message = "`@tw-rejects` is gone: `@throws` names what a `Promise` rejects with";
        gctx.diagnostics
            .warn_span(message, tag.start, tag.end, None, None);
    }
    for (span, message) in doc_comments.unread_features() {
        gctx.diagnostics
            .warn_span(message, span.start, span.end, None, None);
    }

    // Phase 1: Collect type names and populate file scope
    // Swap out diagnostics temporarily to avoid double-borrowing gctx.
    let file_start = gctx.type_arena().len();
    let mut diag = std::mem::take(&mut gctx.diagnostics);
    let registry = first_pass::collect_type_names(program, lib_name, &mut diag, gctx, file_scope);
    gctx.diagnostics = diag;
    let blocks = registry
        .module_blocks
        .values()
        .map(|(specifier, scope)| (specifier, scope));
    for (specifier, &scope) in registry.module_scopes.iter().chain(blocks) {
        let scopes = gctx
            .ambient_module_scopes
            .entry(specifier.clone())
            .or_default();
        if !scopes.contains(&scope) {
            scopes.push(scope);
        }
    }
    // An assigned namespace's members are the module's own declarations, so
    // they resolve and qualify like the module's body.
    for (&scope, specifier) in &registry.assigned_namespaces {
        let scopes = gctx
            .ambient_module_scopes
            .entry(specifier.clone())
            .or_default();
        if !scopes.contains(&scope) {
            scopes.push(scope);
        }
    }

    gctx.info(format!(
        "Collected {} type names from {}",
        registry.types.len(),
        path.display()
    ));

    // Log pending imports found for this file's scope
    let import_logs: Vec<String> = gctx
        .pending_imports
        .iter()
        .filter(|imp| {
            imp.scope == file_scope
                || registry
                    .module_blocks
                    .values()
                    .any(|&(_, s)| s == imp.scope)
        })
        .map(|imp| {
            format!(
                "Import: {} from \"{}\" (pending)",
                imp.local_name, imp.from_module
            )
        })
        .collect();
    for msg in import_logs {
        gctx.info(msg);
    }

    // Phase 2: Populate declarations.
    //
    // Move `scopes` and `diagnostics` out of `gctx` for the duration
    // of the populate pass — both need exclusive `&mut` access (the
    // populate pass appends body scopes for type-parameter-bearing
    // declarations) and we still want a `&` to the type arena. The
    // updated scope arena is moved back into `gctx` afterward.
    let mut scopes = std::mem::take(&mut gctx.scopes);
    let mut diag = std::mem::take(&mut gctx.diagnostics);
    let type_arena_snapshot = gctx.type_arena().to_vec();
    let first_pass::Populated {
        declarations,
        mut namespace_members,
        mut static_sides,
        constructor_classes,
        hoisted,
    } = first_pass::populate_declarations(
        program,
        &registry,
        lib_name,
        &doc_comments,
        &mut diag,
        &mut scopes,
        &type_arena_snapshot,
        file_scope,
    );
    gctx.scopes = scopes;
    gctx.diagnostics = diag;
    maps::read(program, source, file_scope, &gctx.scopes, &mut gctx.reads);

    let mut diag = std::mem::take(&mut gctx.diagnostics);
    let merged = merge_declarations(declarations, |decl| binding_scope(gctx, decl), &mut diag);
    gctx.diagnostics = diag;

    let mut cx = InsertCtx {
        gctx,
        namespace_members: &mut namespace_members,
        static_sides: &mut static_sides,
        constructor_classes: &constructor_classes,
        hoisted: &hoisted,
        constructor_class_ids: std::collections::HashSet::new(),
        dropped: std::collections::HashSet::new(),
        file_scope,
        file_start,
    };
    let mut types: Vec<_> = merged.into_iter().map(|decl| cx.insert(decl)).collect();
    let constructor_class_ids = cx.constructor_class_ids;
    let dropped = cx.dropped;
    types.retain(|id| !dropped.contains(id));

    // A global namespace a module assigns with `export =` exports the
    // module's names, also those a later file reopening it declares.
    let mut modules: Vec<(String, ScopeId)> = registry
        .module_scopes
        .iter()
        .map(|(specifier, &scope)| (specifier.clone(), scope))
        .chain(
            registry
                .assigned_namespaces
                .iter()
                .map(|(&scope, specifier)| (specifier.clone(), scope)),
        )
        .collect();
    modules.sort_by_key(|(specifier, scope)| (specifier.clone(), scope.0));
    if let crate::ir::ModuleContext::Module(lib) = first_pass::file_context(program, lib_name) {
        modules.insert(0, (lib.to_string(), file_scope));
    }
    name_constructor_classes(gctx, &modules, &constructor_class_ids);
    let mut constructor_class_ids: Vec<_> = constructor_class_ids.into_iter().collect();
    constructor_class_ids.sort_by_key(|id| id.index());
    gctx.constructor_classes.extend(constructor_class_ids);
    Ok(ParsedFile {
        types,
        dropped,
        globals: registry.globals,
        modules,
    })
}

struct InsertCtx<'a> {
    gctx: &'a mut GlobalContext,
    namespace_members: &'a mut first_pass::NamespaceMembers,
    static_sides: &'a mut first_pass::StaticSides,
    constructor_classes: &'a [(ScopeId, String)],
    /// The interfaces of this file hoisted from a type written in place.
    hoisted: &'a std::collections::HashSet<(ScopeId, String)>,
    /// The inserted ids of `constructor_classes`.
    constructor_class_ids: std::collections::HashSet<crate::context::TypeId>,
    /// Earlier declarations that merged into a later one and are no longer
    /// declarations of their own.
    dropped: std::collections::HashSet<crate::context::TypeId>,
    file_scope: ScopeId,
    /// Arena length before this file: a lower id is an earlier file's
    /// declaration.
    file_start: usize,
}

impl InsertCtx<'_> {
    /// Insert a populated declaration into the type arena and bind its name
    /// over the phase 1 placeholder, so scope lookups reach the populated
    /// declaration. A namespace's members are inserted the same way first,
    /// giving the namespace their ids. A global also binds in the global
    /// scope, and what a `declare module` block or namespace declaration
    /// exports in the exports its blocks share (`binding_scope`); there, a
    /// name an earlier file declared merges as within one file, and the id
    /// of the merged declaration is returned.
    fn insert(&mut self, mut decl: crate::ir::TypeDeclaration) -> crate::context::TypeId {
        let members = match &mut decl.kind {
            crate::ir::TypeKind::Namespace(ns) => {
                let member_decls = self
                    .namespace_members
                    .remove(&ns.child_scope)
                    .unwrap_or_default();
                let mut diag = std::mem::take(&mut self.gctx.diagnostics);
                let gctx = &*self.gctx;
                let member_decls =
                    merge_declarations(member_decls, |d| binding_scope(gctx, d), &mut diag);
                self.gctx.diagnostics = diag;
                let mut ids = Vec::new();
                for member in member_decls {
                    let id = self.insert(member);
                    if !ids.contains(&id) {
                        ids.push(id);
                    }
                }
                ns.declarations = ids;
                Some(ns.child_scope)
            }
            _ => None,
        };
        let file_scope = self.file_scope;
        let decl_scope = decl.scope_id;
        let global = (decl.module_context == crate::ir::ModuleContext::Global
            && decl_scope == file_scope)
            .then(|| self.gctx.scopes.get(file_scope).parent)
            .flatten();
        let shared = Some(binding_scope(self.gctx, &decl)).filter(|&s| s != decl_scope);
        let block = global.or(shared).unwrap_or(decl_scope);
        let static_side = match &decl.kind {
            crate::ir::TypeKind::Variable(v) => {
                self.static_sides.remove(&(decl_scope, v.js_name.clone()))
            }
            crate::ir::TypeKind::Class(c) => {
                self.static_sides.remove(&(decl_scope, c.name.clone()))
            }
            _ => None,
        };
        let placeholder = binding_name(&decl.kind);
        let constructor_class = matches!(&decl.kind, crate::ir::TypeKind::Class(c)
            if self.constructor_classes.contains(&(decl_scope, c.name.clone())));
        let hoisted = matches!(&decl.kind, crate::ir::TypeKind::Interface(i)
            if self.hoisted.contains(&(decl_scope, i.name.clone())));
        let mut type_id = self.gctx.insert_type(decl);
        if hoisted {
            self.gctx.hoisted_type_ids.insert(type_id);
        }
        if constructor_class {
            self.constructor_class_ids.insert(type_id);
        }
        if let Some(class) = static_side {
            self.gctx.static_sides.insert(type_id, class);
        }
        let earlier: Vec<_> = placeholder
            .as_ref()
            .map(|local| self.gctx.declarations(block, local))
            .unwrap_or_default()
            .iter()
            .copied()
            .filter(|id| id.index() < self.file_start)
            .collect();
        for existing in earlier {
            if self.merge_into(existing, type_id) {
                // What an earlier file hoisted is declared by this one.
                if !hoisted {
                    self.gctx.hoisted_type_ids.remove(&existing);
                }
                type_id = existing;
                break;
            }
        }
        let gctx = &mut *self.gctx;
        if let crate::ir::TypeKind::Variable(v) = &gctx.get_type(type_id).kind {
            if type_path(&v.type_ref).is_some() && !gctx.ctor_vars.contains(&(type_id, block)) {
                gctx.ctor_vars.push((type_id, block));
            }
        }
        let merged = &gctx.get_type(type_id).kind;
        let name = declaration_name(merged);
        let local = binding_name(merged);
        let binds_value = is_value(merged);
        // A namespace merged with a same-named class, function or
        // interface leaves that declaration as the name's type, and a value
        // never takes a type's binding.
        let yields = |gctx: &GlobalContext, scope: ScopeId| {
            name.as_ref().is_some_and(|name| {
                gctx.scopes.get(scope).get(name).is_some_and(|id| {
                    id != type_id
                        && !gctx.builtin_type_ids.contains(&id)
                        && match &gctx.get_type(id).kind {
                            crate::ir::TypeKind::Namespace(_) => false,
                            kind => members.is_some() || (binds_value && !is_value(kind)),
                        }
                })
            })
        };
        let binds = shared.unwrap_or(decl_scope);
        if let Some(name) = name.as_ref().filter(|_| !yields(gctx, binds)) {
            gctx.scopes.insert(binds, name.clone(), type_id);
        }
        if let (Some(global), Some(name)) = (global, name.as_ref()) {
            if let Some(members) = members {
                gctx.scopes.insert_namespace(global, name.clone(), members);
            }
            if !yields(gctx, global) {
                gctx.scopes.insert(global, name.clone(), type_id);
            }
        }
        if let Some(local) = local {
            gctx.declare(block, &local, type_id);
            if shared.is_some() {
                gctx.declare(decl_scope, &local, type_id);
            }
            if global.is_some() {
                prefer_global_type(gctx, block, &local);
            }
        }
        type_id
    }

    /// Merge the declaration `new` into `existing` where the two would merge
    /// within one file. Returns whether they merged.
    fn merge_into(
        &mut self,
        existing: crate::context::TypeId,
        new: crate::context::TypeId,
    ) -> bool {
        use crate::ir::TypeKind;
        let mut base = self.gctx.get_type(existing).clone();
        let incoming = self.gctx.get_type(new).clone();
        if let (TypeKind::Namespace(a), TypeKind::Namespace(b)) = (&mut base.kind, &incoming.kind) {
            if a.child_scope != b.child_scope {
                return false;
            }
            for id in &b.declarations {
                if !a.declarations.contains(id) {
                    a.declarations.push(*id);
                }
            }
            *self.gctx.get_type_mut(existing) = base;
            return true;
        }
        // A redeclared `var` has the same type, so it is one variable.
        if let (TypeKind::Variable(a), TypeKind::Variable(b)) = (&mut base.kind, &incoming.kind) {
            if !redeclare(a, b) {
                return false;
            }
            *self.gctx.get_type_mut(existing) = base;
            let sides = &mut self.gctx.static_sides;
            if let Some(side) = sides.remove(&new) {
                sides.entry(existing).or_insert(side);
            }
            return true;
        }
        let sides = &mut self.gctx.static_sides;
        let pair = match (&base.kind, &incoming.kind) {
            // An interface and a constructor-shaped `var` declared in
            // different files are one class, as within a file.
            (TypeKind::Interface(_), TypeKind::Variable(_)) => match sides.get(&new) {
                Some(side) => vec![base, side.clone()],
                None => return false,
            },
            (TypeKind::Variable(_), TypeKind::Interface(_)) => match sides.get(&existing) {
                Some(side) => vec![side.clone(), incoming],
                None => return false,
            },
            // A constructor-shaped `var`'s class without its construct
            // instance, which the interface replaces.
            (TypeKind::Interface(_), TypeKind::Class(_)) if sides.contains_key(&new) => {
                vec![base, sides[&new].clone()]
            }
            (TypeKind::Class(_), TypeKind::Interface(_)) if sides.contains_key(&existing) => {
                vec![sides[&existing].clone(), incoming]
            }
            _ => vec![base, incoming],
        };
        let merged = merge_declarations(pair, |_| ScopeId(0), &mut self.gctx.diagnostics);
        match <[_; 1]>::try_from(merged) {
            Ok([merged]) => {
                *self.gctx.get_type_mut(existing) = merged;
                self.gctx.static_sides.remove(&existing);
                true
            }
            Err(_) => false,
        }
    }
}

/// Makes `base` the one variable that `again`, its declaration in a later
/// file, declares too, with what `again` says of its constants: the widths
/// it states for a numeric literal of the same value, and the properties
/// it adds to an object of constants, those of another value among them.
/// False for a `const` of another numeric literal, which is no declaration
/// of the constant `base` is.
fn redeclare(base: &mut crate::ir::VariableDecl, again: &crate::ir::VariableDecl) -> bool {
    let another = base.type_ref.restated_by(&again.type_ref) == Some(false);
    if another && base.is_const && again.is_const {
        return false;
    }
    if base.constants.is_empty() {
        return true;
    }
    for g in &again.constants {
        let declared = base
            .constants
            .iter_mut()
            .any(|c| c.js_name == g.js_name && c.type_ref.restated_by(&g.type_ref) == Some(true));
        if !declared {
            base.constants.push(g.clone());
        }
    }
    true
}

/// Binds `import` to a module the inputs already hold, a `declare module`
/// block or a parsed file, without reading one.
pub(crate) fn bind_declared_import(
    gctx: &mut crate::context::GlobalContext,
    import: &scope::PendingImport,
) -> bool {
    let ambient = gctx
        .ambient_module_scopes
        .get(&import.from_module)
        .cloned()
        .unwrap_or_default();
    if ambient
        .into_iter()
        .any(|scope| bind_import(gctx, import, scope, true))
    {
        return true;
    }
    match gctx.find_module(&import.from_module) {
        Some(id) => {
            let target = gctx.get_module(id).scope;
            bind_import(gctx, import, target, false)
        }
        None => false,
    }
}

/// Bind an import to what its name means in the exporting scope: a type, a
/// namespace, or both when they merge. Returns whether either was found.
///
/// `own_only` restricts the lookup to names `target` declares itself, for a
/// `declare module` block whose parent scope is the enclosing file's.
fn bind_import(
    gctx: &mut crate::context::GlobalContext,
    import: &scope::PendingImport,
    target: ScopeId,
    own_only: bool,
) -> bool {
    // `import * as A` makes `A` a namespace whose members are the module's
    // own scope. `export *` also registers as `*` but binds no local name.
    if import.original_name == "*" {
        if import.local_name == "*" {
            return false;
        }
        gctx.scopes
            .insert_namespace(import.scope, import.local_name.clone(), target);
        return true;
    }
    // An import names an export, which the module's export map binds to a
    // local name; they differ for `export { local as public }`.
    let Some((name, bindings)) = gctx.exports.binding(target, &import.original_name) else {
        return false;
    };
    let name = &name.to_string();
    let (type_id, members) = if own_only {
        let scope = gctx.scopes.get(bindings);
        (scope.get(name), scope.namespace(name))
    } else {
        (
            gctx.scopes.resolve(bindings, name),
            gctx.scopes.resolve_namespace(bindings, name),
        )
    };
    if let Some(type_id) = type_id {
        gctx.scopes
            .insert(import.scope, import.local_name.clone(), type_id);
    }
    if let Some(members) = members {
        gctx.scopes
            .insert_namespace(import.scope, import.local_name.clone(), members);
    }
    type_id.is_some() || members.is_some()
}

/// Bind each `import N = A.B` to what its path means where it is written,
/// as [`bind_import`] binds an import: a declaration, a namespace, or
/// both. One that names an alias is bound after it; one that names
/// nothing yet stays pending.
fn bind_aliases(gctx: &mut GlobalContext) {
    loop {
        let pending = std::mem::take(&mut gctx.pending_aliases);
        let count = pending.len();
        for alias in pending {
            let type_id = gctx.resolve_path(alias.scope, &alias.path);
            let members = gctx.resolve_namespace_path(alias.scope, &alias.path);
            if let Some(type_id) = type_id {
                gctx.scopes
                    .insert(alias.scope, alias.local_name.clone(), type_id);
            }
            if let Some(members) = members {
                gctx.scopes
                    .insert_namespace(alias.scope, alias.local_name.clone(), members);
            }
            if type_id.is_none() && members.is_none() {
                gctx.pending_aliases.push(alias);
            }
        }
        if gctx.pending_aliases.len() == count {
            break;
        }
    }
}

/// Merge the declarations of one container (a file's top level, a module
/// body, a namespace body, or two files' declarations of one global) by
/// name, as TypeScript merges the declarations of a symbol: an interface
/// with a class, namespaces, and a function's overloads.
///
/// `container` gives the scope a declaration is bound in; only declarations
/// in the same one merge.
fn merge_declarations(
    declarations: Vec<crate::ir::TypeDeclaration>,
    container: impl Fn(&crate::ir::TypeDeclaration) -> ScopeId + Copy,
    diag: &mut crate::util::diagnostics::DiagnosticCollector,
) -> Vec<crate::ir::TypeDeclaration> {
    merge_function_overloads(
        merge_namespaces(merge_class_pairs(declarations, container, diag)),
        container,
    )
}

/// Merge each function's declarations into its first, whose overloads the
/// later ones become: TypeScript overloads are one JS function at runtime.
fn merge_function_overloads(
    declarations: Vec<crate::ir::TypeDeclaration>,
    container: impl Fn(&crate::ir::TypeDeclaration) -> ScopeId,
) -> Vec<crate::ir::TypeDeclaration> {
    use crate::ir::{FunctionOverload, ModuleContext, TypeKind};

    let mut first: std::collections::HashMap<(String, ModuleContext, ScopeId), usize> =
        std::collections::HashMap::new();
    let mut result: Vec<crate::ir::TypeDeclaration> = Vec::new();
    for decl in declarations {
        if let TypeKind::Function(f) = &decl.kind {
            let key = (
                f.js_name.clone(),
                decl.module_context.clone(),
                container(&decl),
            );
            if let Some(&i) = first.get(&key) {
                if let TypeKind::Function(base) = &mut result[i].kind {
                    base.overloads.push(FunctionOverload {
                        type_params: f.type_params.clone(),
                        params: f.params.clone(),
                        return_type: f.return_type.clone(),
                        body_scope: f.body_scope,
                        throws: f.throws.clone(),
                        doc: decl.doc.clone(),
                    });
                    base.overloads.extend(f.overloads.iter().cloned());
                }
                continue;
            }
            first.insert(key, result.len());
        }
        result.push(decl);
    }
    result
}

/// Resolve unresolved imports by finding and parsing dependency files.
///
/// Iterates until no new files are discovered (handles transitive deps).
fn resolve_imports(
    gctx: &mut GlobalContext,
    builtin: ScopeId,
    file_scopes: &mut Vec<ScopeId>,
    scope_dirs: &mut std::collections::HashMap<ScopeId, PathBuf>,
    parsed_files: &mut std::collections::HashMap<PathBuf, ScopeId>,
    lib_name: Option<&str>,
) -> Result<()> {
    // Track modules that we've already tried and failed to resolve,
    // so we don't re-attempt them on every iteration.
    let mut failed_modules: std::collections::HashSet<String> = std::collections::HashSet::new();

    loop {
        // Drain pending imports that haven't been resolved yet.
        let pending: Vec<scope::PendingImport> = gctx
            .pending_imports
            .drain(..)
            .filter(|p| !failed_modules.contains(&p.from_module))
            .collect();

        if pending.is_empty() {
            break;
        }

        let mut progress = false;
        let mut still_pending = Vec::new();

        for import in pending {
            // A `declare module "x"` block in any parsed file can satisfy
            // the import. Its bindings live in the module's own scopes,
            // which aren't on the importer's scope chain. A name the
            // blocks don't declare falls through to file resolution, as
            // the block may only augment a module backed by a file.
            let ambient = gctx
                .ambient_module_scopes
                .get(&import.from_module)
                .cloned()
                .unwrap_or_default();
            if ambient
                .into_iter()
                .any(|scope| bind_import(gctx, &import, scope, true))
            {
                continue;
            }

            // Check if we already have this module registered
            if let Some(module_id) = gctx.find_module(&import.from_module) {
                // Look up the name in the target module's scope
                let target_scope = gctx.get_module(module_id).scope;
                if !bind_import(gctx, &import, target_scope, false) {
                    gctx.warn(format!(
                        "Import `{}` not found in module \"{}\"",
                        import.original_name, import.from_module
                    ));
                }
                continue;
            }

            // As in TypeScript, a module name resolves from the file the
            // import is written in, also inside a `declare module` block.
            let base_dir = gctx
                .scopes
                .file_scope(import.scope)
                .and_then(|file| scope_dirs.get(&file))
                .cloned()
                .unwrap_or_else(|| PathBuf::from("."));
            let resolved_path = resolve::resolve_module(&import.from_module, &base_dir);

            if let Some(path) = resolved_path {
                let canonical = path.canonicalize().unwrap_or_else(|_| path.clone());

                if let Some(&file) = parsed_files.get(&canonical) {
                    // An input file, or one another specifier names too.
                    // What it exports of another file is bound in its turn.
                    if bind_import(gctx, &import, file, false) {
                        progress = true;
                    } else {
                        still_pending.push(import);
                    }
                } else {
                    gctx.info(format!(
                        "Resolving import \"{}\" → {}",
                        import.from_module,
                        path.display()
                    ));

                    match std::fs::read_to_string(&path) {
                        Ok(source) => {
                            let dep_scope = gctx.create_child_scope(builtin);
                            file_scopes.push(dep_scope);
                            parsed_files.insert(canonical, dep_scope);
                            if let Some(parent) = path.parent() {
                                scope_dirs.insert(dep_scope, parent.to_path_buf());
                            }

                            let module_id =
                                gctx.register_module(import.from_module.clone(), dep_scope);

                            match parse_single_file(&source, &path, lib_name, gctx, dep_scope) {
                                Ok(dep_type_ids) => {
                                    gctx.get_module_mut(module_id).types = dep_type_ids.types;
                                    progress = true;
                                    // The name may be an alias the file exports.
                                    bind_aliases(gctx);

                                    // Now resolve the imported name from the dep's scope
                                    if !bind_import(gctx, &import, dep_scope, false) {
                                        gctx.warn(format!(
                                            "Import `{}` not found in \"{}\"",
                                            import.original_name, import.from_module
                                        ));
                                    }
                                }
                                Err(e) => {
                                    gctx.warn(format!(
                                        "Failed to parse dependency \"{}\" ({}): {e}",
                                        import.from_module,
                                        path.display()
                                    ));
                                    failed_modules.insert(import.from_module.clone());
                                }
                            }
                        }
                        Err(e) => {
                            gctx.warn(format!(
                                "Failed to read dependency \"{}\" ({}): {e}",
                                import.from_module,
                                path.display()
                            ));
                            failed_modules.insert(import.from_module.clone());
                        }
                    }
                }
            } else {
                gctx.warn(format!(
                    "Could not resolve import \"{}\" — use --external to map this type",
                    import.from_module
                ));
                failed_modules.insert(import.from_module.clone());
            }
        }

        gctx.pending_imports.extend(still_pending);

        if !progress {
            break;
        }
    }

    Ok(())
}

/// Keep one declaration per namespace. TypeScript merges repeated
/// `namespace Foo { ... }` blocks, which already share one member scope and
/// so one entry in the populated members, so only the first block's
/// declaration is kept and codegen produces a single `mod foo { ... }`.
fn merge_namespaces(
    declarations: Vec<crate::ir::TypeDeclaration>,
) -> Vec<crate::ir::TypeDeclaration> {
    let mut first = std::collections::HashMap::new();
    let mut result: Vec<crate::ir::TypeDeclaration> = Vec::new();
    for decl in declarations {
        if let crate::ir::TypeKind::Namespace(ns) = &decl.kind {
            if let Some(&i) = first.get(&ns.child_scope) {
                let kept: &mut crate::ir::TypeDeclaration = &mut result[i];
                docs::merge_stated(&mut kept.doc, &decl.doc);
                continue;
            }
            first.insert(ns.child_scope, result.len());
        }
        result.push(decl);
    }
    result
}

/// The scope a declaration is bound in (see `GlobalContext::binding_scope`).
pub(crate) fn binding_scope(gctx: &GlobalContext, decl: &crate::ir::TypeDeclaration) -> ScopeId {
    binding_name(&decl.kind).map_or(decl.scope_id, |local| {
        gctx.binding_scope(decl.scope_id, &local)
    })
}

/// The local name a declaration binds in its block: what an export map
/// refers to it by. A function or variable's own name is its Rust name, so
/// this is its JS name.
pub(crate) fn binding_name(kind: &crate::ir::TypeKind) -> Option<String> {
    match kind {
        crate::ir::TypeKind::Function(f) => Some(f.js_name.clone()),
        crate::ir::TypeKind::Variable(v) => Some(v.js_name.clone()),
        kind => declaration_name(kind),
    }
}

/// Give each `var X: XConstructor` the static side its type describes, as
/// TypeScript's checker types a declaration: once every file is bound, from
/// the declaration's own location. `XConstructor` resolves from the var's
/// scope, with the declarations of every file merged, and when it has
/// constructor shape its construct signature and members are the
/// constructor and statics of the var's class. That class is the instance
/// type `X` declared in the var's container, which becomes a class, or for
/// a module's var alone, the var itself. The constructor interface is the
/// class's static side rather than a type of its own; a var of one with no
/// class stays a value of that type.
fn bind_constructor_vars(gctx: &mut GlobalContext, module: &mut Module) {
    use crate::ir::{ClassDecl, Member, ModuleContext, TypeKind};
    let mut dropped = std::collections::HashSet::new();
    let mut consumed = std::collections::HashSet::new();
    let mut constructor_classes = std::collections::HashSet::new();
    for (var, block) in std::mem::take(&mut gctx.ctor_vars) {
        let decl = gctx.get_type(var).clone();
        let TypeKind::Variable(v) = &decl.kind else {
            continue;
        };
        let Some(ctor) =
            type_path(&v.type_ref).and_then(|path| gctx.resolve_path(decl.scope_id, &path))
        else {
            continue;
        };
        let TypeKind::Interface(side) = &gctx.get_type(ctor).kind else {
            continue;
        };
        let prototype = side
            .members
            .iter()
            .any(|m| matches!(m, Member::Getter(g) if g.js_name == "prototype"));
        if side.construct.is_empty() && !prototype {
            continue;
        }
        let mut members: Vec<Member> = side
            .construct
            .iter()
            .cloned()
            .map(Member::Constructor)
            .collect();
        members.extend(static_members(&side.members));
        let instance = gctx
            .declarations(block, &v.js_name)
            .iter()
            .copied()
            .find(|&id| {
                id != ctor
                    && matches!(
                        gctx.get_type(id).kind,
                        TypeKind::Interface(_) | TypeKind::Class(_)
                    )
            });
        let (class_id, mut class) = match instance {
            Some(id) => {
                dropped.insert(var);
                let class = match gctx.get_type(id).kind.clone() {
                    TypeKind::Class(c) => c,
                    TypeKind::Interface(i) => {
                        skip_call_signatures(&i, &mut gctx.diagnostics);
                        ClassDecl {
                            name: i.name.clone(),
                            js_name: i.name,
                            type_params: i.type_params,
                            extends: i.extends,
                            is_abstract: false,
                            members: i.members,
                            body_scope: i.body_scope,
                        }
                    }
                    _ => unreachable!(),
                };
                (id, class)
            }
            None if matches!(decl.module_context, ModuleContext::Module(_)) => {
                constructor_classes.insert(var);
                // The class is a type, which the var's phase 1 placeholder
                // stood in for.
                for scope in [decl.scope_id, block] {
                    gctx.scopes.insert(scope, v.js_name.clone(), var);
                }
                let class = ClassDecl {
                    name: v.js_name.clone(),
                    js_name: v.js_name.clone(),
                    type_params: vec![],
                    extends: Vec::new(),
                    is_abstract: false,
                    members: vec![],
                    body_scope: decl.scope_id,
                };
                (var, class)
            }
            None => continue,
        };
        merge_members(
            &mut members,
            std::mem::take(&mut class.members),
            Declared::Later,
        );
        class.members = members;
        let target = gctx.get_type_mut(class_id);
        target.kind = TypeKind::Class(class);
        if class_id != var {
            target.doc = docs::var_class_doc(&target.doc, &decl.doc);
        }
        consumed.insert(ctor);
    }
    let mut stack = module.types.clone();
    while let Some(id) = stack.pop() {
        match &gctx.get_type(id).kind {
            TypeKind::Interface(i) if !i.construct.is_empty() && !consumed.contains(&id) => {
                let name = i.name.clone();
                gctx.diagnostics.warn(format!(
                    "Construct signature on `{name}` is not a class constructor, skipping"
                ));
            }
            TypeKind::Namespace(ns) => stack.extend(&ns.declarations),
            _ => {}
        }
    }
    dropped.extend(consumed);
    gctx.drop_types(&dropped);
    module.types.retain(|id| !dropped.contains(id));
    let modules: Vec<(String, ScopeId)> = module
        .module_roots
        .iter()
        .map(|(specifier, root)| (specifier.clone(), root.exports))
        .collect();
    name_constructor_classes(gctx, &modules, &constructor_classes);
    absorb_instance_interfaces(gctx, module);
}

/// Collapse the split-declaration pattern
///
/// ```ts
/// interface EmailMessage { readonly from: string; }
/// declare module "cloudflare:email" {
///   let _EmailMessage: { new (from: string, …): EmailMessage };
///   export { _EmailMessage as EmailMessage };
/// }
/// ```
///
/// into one class: the module-scoped constructor variable is the class, and
/// the global interface its construct signature returns, named like the
/// class's export, is its instance shape. The interface's members move onto
/// the class and the interface is dropped. The class keeps its module scope
/// (its exports decide its surface), and every binding of the interface is
/// rebound to it, so every reference to the interface resolves to the
/// class. Every file's declarations of the interface have merged by now, so
/// file and declaration order don't matter.
///
/// The construct signature names the instance type by its public name, and
/// it is the global interface only if that is what the name resolves to
/// from the module (or the class itself, which its export names there), so
/// a module declaring its own type of that name keeps it.
fn absorb_instance_interfaces(gctx: &mut GlobalContext, module: &mut Module) {
    use crate::ir::{Heritage, ModuleContext, TypeKind};
    let global = module.global_scope;
    let mut absorbed = std::collections::HashMap::new();
    for class_id in std::mem::take(&mut gctx.constructor_classes) {
        let decl = gctx.get_type(class_id);
        let TypeKind::Class(class) = &decl.kind else {
            continue;
        };
        if !matches!(decl.module_context, ModuleContext::Module(_)) {
            continue;
        }
        let Some(Heritage { type_ref, scope }) = class.extends.first() else {
            continue;
        };
        let Some(public) = type_ref.as_ident() else {
            continue;
        };
        let exports = gctx
            .scopes
            .get(decl.scope_id)
            .exports
            .unwrap_or(decl.scope_id);
        let exported = gctx
            .exports
            .binding(exports, public)
            .is_some_and(|(local, bound)| gctx.declarations(bound, local).contains(&class_id));
        if !exported {
            continue;
        }
        let iface_id = gctx
            .scopes
            .get(global)
            .get(public)
            .filter(|&id| matches!(gctx.get_type(id).kind, TypeKind::Interface(_)));
        let Some(iface_id) = iface_id else {
            continue;
        };
        let from_module = gctx.scopes.resolve(*scope, public);
        if from_module != Some(iface_id) && from_module != Some(class_id) {
            continue;
        }
        let TypeKind::Interface(iface) = gctx.get_type(iface_id).kind.clone() else {
            unreachable!()
        };
        skip_call_signatures(&iface, &mut gctx.diagnostics);
        let iface_doc = gctx.get_type(iface_id).doc.clone();
        let target = gctx.get_type_mut(class_id);
        target.doc = docs::var_class_doc(&iface_doc, &target.doc);
        let TypeKind::Class(class) = &mut target.kind else {
            unreachable!()
        };
        merge_members(&mut class.members, iface.members, Declared::Later);
        class.extends = iface.extends;
        if class.type_params.is_empty() {
            class.type_params = iface.type_params;
            class.body_scope = iface.body_scope;
        }
        absorbed.insert(iface_id, class_id);
    }
    if absorbed.is_empty() {
        return;
    }
    gctx.scopes.rebind(&absorbed);
    let dropped: std::collections::HashSet<_> = absorbed.into_keys().collect();
    gctx.drop_types(&dropped);
    module.types.retain(|id| !dropped.contains(id));
}

/// The path a reference to a non-generic named type names (`XConstructor`,
/// `N.XConstructor`).
fn type_path(ty: &crate::ir::TypeRef) -> Option<String> {
    match ty {
        crate::ir::TypeRef::Reference {
            segments,
            generic_args,
        } if generic_args.is_empty() => Some(segments.join(".")),
        _ => None,
    }
}

/// An interface's members as statics, where an interface describes a
/// constructor. Its `prototype` is the instance type, not a static.
fn static_members(members: &[crate::ir::Member]) -> Vec<crate::ir::Member> {
    use crate::ir::Member;
    members
        .iter()
        .filter_map(|m| match m {
            Member::Getter(g) if g.js_name != "prototype" => {
                Some(Member::StaticGetter(crate::ir::StaticGetterMember {
                    scope: g.scope,
                    js_name: g.js_name.clone(),
                    type_ref: g.type_ref.clone(),
                    optional: g.optional,
                    doc: g.doc.clone(),
                    throws: g.throws.clone(),
                }))
            }
            Member::Setter(s) if s.js_name != "prototype" => {
                Some(Member::StaticSetter(crate::ir::StaticSetterMember {
                    scope: s.scope,
                    js_name: s.js_name.clone(),
                    type_ref: s.type_ref.clone(),
                    doc: s.doc.clone(),
                }))
            }
            Member::Method(m) => Some(Member::StaticMethod(crate::ir::StaticMethodMember {
                name: m.name.clone(),
                js_name: m.js_name.clone(),
                type_params: m.type_params.clone(),
                params: m.params.clone(),
                return_type: m.return_type.clone(),
                doc: m.doc.clone(),
                throws: m.throws.clone(),
                body_scope: m.body_scope,
            })),
            _ => None,
        })
        .collect()
}

/// Name each constructor `var`'s class by its module's export map: the first
/// name it is exported under, unless it is exported under its own. A default
/// export has no name of its own, so it keeps the local one. Within the
/// module the class's name refers to it, as it would had it been declared
/// under that name.
fn name_constructor_classes(
    gctx: &mut GlobalContext,
    modules: &[(String, ScopeId)],
    classes: &std::collections::HashSet<crate::context::TypeId>,
) {
    let mut named = std::collections::HashSet::new();
    for &(_, scope) in modules {
        let mut entries: Vec<(String, String, ScopeId)> = gctx
            .exports
            .bindings(scope)
            .map(|(public, local, bindings)| (public.to_string(), local.to_string(), bindings))
            .collect();
        entries.sort_by_key(|(public, _, _)| public == "default");
        for (public, local, bindings) in entries {
            if gctx.exports.local_name(scope, &local) == Some(local.as_str()) {
                continue;
            }
            for id in gctx.declarations(bindings, &local).to_vec() {
                if !classes.contains(&id) || !named.insert(id) {
                    continue;
                }
                let name = first_pass::rust_name(&local, &public).to_string();
                let decl = gctx.get_type_mut(id);
                let decl_scope = decl.scope_id;
                if let crate::ir::TypeKind::Class(c) = &mut decl.kind {
                    c.name = name.clone();
                    c.js_name = public.clone();
                }
                if gctx.scopes.get(decl_scope).get(&name).is_none() {
                    gctx.scopes.insert(decl_scope, name, id);
                }
            }
        }
    }
}

/// Make the type among the global declarations of `name` what each declaring
/// file's scope binds it to. A value's phase 1 placeholder holds the name
/// there, and within one file the type's population replaces it, but a
/// type another file declares would be shadowed by it.
fn prefer_global_type(gctx: &mut GlobalContext, global: ScopeId, name: &str) {
    use crate::ir::TypeKind;
    let ids = gctx.declarations(global, name).to_vec();
    let Some(&ty) = ids.iter().find(|&&id| {
        !matches!(
            gctx.get_type(id).kind,
            TypeKind::Function(_) | TypeKind::Variable(_) | TypeKind::Namespace(_)
        )
    }) else {
        return;
    };
    for id in ids {
        let scope = gctx.get_type(id).scope_id;
        let shadows = gctx
            .scopes
            .get(scope)
            .get(name)
            .is_some_and(|bound| is_value(&gctx.get_type(bound).kind));
        if shadows {
            gctx.scopes.insert(scope, name.to_string(), ty);
        }
    }
}

fn is_value(kind: &crate::ir::TypeKind) -> bool {
    matches!(
        kind,
        crate::ir::TypeKind::Function(_) | crate::ir::TypeKind::Variable(_)
    )
}

/// Extract the name from a declaration kind, if it has one.
pub(crate) fn declaration_name(kind: &crate::ir::TypeKind) -> Option<String> {
    use crate::ir::TypeKind;
    match kind {
        TypeKind::Class(c) => Some(c.name.clone()),
        TypeKind::Interface(i) => Some(i.name.clone()),
        TypeKind::DiscriminatedUnion(d) => Some(d.name.clone()),
        TypeKind::TypeAlias(a) => Some(a.name.clone()),
        TypeKind::StringEnum(e) => Some(e.name.clone()),
        TypeKind::NumericEnum(e) => Some(e.name.clone()),
        TypeKind::TsEnum(e) => Some(e.name.clone()),
        TypeKind::Function(f) => Some(f.name.clone()),
        TypeKind::Variable(v) => Some(v.name.clone()),
        TypeKind::Namespace(n) => Some(n.name.clone()),
    }
}

/// Which of two merging declarations a member list being merged in came
/// from, relative to the one it merges into.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Declared {
    Earlier,
    Later,
}

/// Merge the members of another declaration of the same symbol into `base`,
/// as TypeScript merges member tables. Methods, static methods and
/// constructors are overloads: TypeScript takes a member's signatures from
/// all of its declarations, and overload resolution tries the later
/// declaration's before the earlier's, so they accumulate in that order.
/// Any other member is one entry per (kind, name), which `incoming` replaces
/// in place, as merged properties must agree in type. A static of one
/// numeric literal keeps the widths the one it replaces states, and one of
/// another value is kept beside it, for lowering to report.
pub(crate) fn merge_members(
    base: &mut Vec<crate::ir::Member>,
    incoming: Vec<crate::ir::Member>,
    declared: Declared,
) {
    use std::collections::HashMap;

    let own = base.len();
    let mut by_key: HashMap<MemberKey, usize> = HashMap::new();
    for (i, m) in base.iter().enumerate() {
        by_key.entry(member_key(m)).or_insert(i);
    }

    // A later declaration's overloads go before the first of `base`'s own
    // same-keyed ones, keeping their order.
    let mut later: HashMap<MemberKey, Vec<crate::ir::Member>> = HashMap::new();
    for mut m in incoming {
        let key = member_key(&m);
        match by_key.get(&key) {
            Some(&idx) if is_overload(&m) && declared == Declared::Later && idx < own => {
                later.entry(key).or_default().push(m);
            }
            Some(_) if is_overload(&m) => base.push(m),
            // A constant of another value is no declaration of this one.
            Some(&idx) if restate(&base[idx], &mut m) == Some(false) => base.push(m),
            Some(&idx) => base[idx] = m,
            None => {
                by_key.insert(key, base.len());
                base.push(m);
            }
        }
    }
    if later.is_empty() {
        return;
    }
    for m in std::mem::take(base) {
        if let Some(overloads) = later.remove(&member_key(&m)) {
            base.extend(overloads);
        }
        base.push(m);
    }
}

/// Where `earlier` and `later` are each a static of one numeric literal,
/// whether of one value, which declares one constant: `later`, which
/// replaces `earlier`, then states the widths that states too.
fn restate(earlier: &crate::ir::Member, later: &mut crate::ir::Member) -> Option<bool> {
    use crate::ir::Member;
    let (Member::StaticGetter(a), Member::StaticGetter(b)) = (earlier, later) else {
        return None;
    };
    let mut both = a.type_ref.clone();
    let same = both.restated_by(&b.type_ref)?;
    if same {
        b.type_ref = both;
    }
    Some(same)
}

/// Whether a member is one of possibly several overloads of its key.
fn is_overload(member: &crate::ir::Member) -> bool {
    matches!(
        member,
        crate::ir::Member::Method(_)
            | crate::ir::Member::StaticMethod(_)
            | crate::ir::Member::Constructor(_)
    )
}

/// A lightweight key for member deduplication.
///
/// Getters and setters for the same JS property name get distinct keys,
/// since they are independent bindings that should not overwrite each other.
#[derive(Debug, PartialEq, Eq, Hash)]
pub enum MemberKey {
    Constructor,
    StaticMethod(String),
    StaticGetter(String),
    StaticSetter(String),
    Proto(String),
    ProtoGetter(String),
    ProtoSetter(String),
}

/// The key `member` is deduplicated under.
pub fn member_key(member: &crate::ir::Member) -> MemberKey {
    match member {
        crate::ir::Member::Constructor(_) => MemberKey::Constructor,
        crate::ir::Member::StaticMethod(m) => MemberKey::StaticMethod(m.name.clone()),
        crate::ir::Member::StaticGetter(g) => MemberKey::StaticGetter(g.js_name.clone()),
        crate::ir::Member::StaticSetter(s) => MemberKey::StaticSetter(s.js_name.clone()),
        crate::ir::Member::Method(m) => MemberKey::Proto(m.name.clone()),
        crate::ir::Member::Getter(g) => MemberKey::ProtoGetter(g.js_name.clone()),
        crate::ir::Member::Setter(s) => MemberKey::ProtoSetter(s.js_name.clone()),
        crate::ir::Member::IndexSignature(i) if i.is_static => {
            MemberKey::StaticMethod("[index]".to_string())
        }
        crate::ir::Member::IndexSignature(_) => MemberKey::Proto("[index]".to_string()),
    }
}

/// The parents of a declaration merged into another, after its own: a
/// class keeps every parent of the interfaces merged into it.
fn merge_parents(into: &mut Vec<crate::ir::Heritage>, from: &[crate::ir::Heritage]) {
    for parent in from {
        if !into.contains(parent) {
            into.push(parent.clone());
        }
    }
}

/// Merge declarations with the same name AND the same module context:
/// - Interface + Interface → merge members (TypeScript declaration merging)
/// - Interface + Class → merge interface members into class (var+interface pattern)
/// - Class + Class → merge members, for a redeclared constructor `var`
///
/// Pairs TypeScript rejects as duplicates, such as two `class` declarations
/// or a type alias promoted to an interface beside an interface, never get
/// here: phase 1 skips the later one (`CollectCtx::declare_type`).
///
/// Types in different module contexts (e.g. a global `interface EmailMessage`
/// and a `cloudflare:email`-scoped `class EmailMessage`) intentionally do NOT
/// merge — they're distinct Rust types that happen to share a JS name.
fn merge_class_pairs(
    declarations: Vec<crate::ir::TypeDeclaration>,
    container: impl Fn(&crate::ir::TypeDeclaration) -> ScopeId,
    diag: &mut crate::util::diagnostics::DiagnosticCollector,
) -> Vec<crate::ir::TypeDeclaration> {
    use crate::ir::{ModuleContext, TypeDeclaration, TypeKind};
    use std::collections::HashMap;

    type Key = (String, ModuleContext, ScopeId);
    let mut class_map: HashMap<Key, usize> = HashMap::new();
    let mut iface_map: HashMap<Key, usize> = HashMap::new();
    let mut result: Vec<TypeDeclaration> = Vec::new();

    for decl in declarations {
        match &decl.kind {
            TypeKind::Class(class_decl) => {
                let key = (
                    class_decl.name.clone(),
                    decl.module_context.clone(),
                    container(&decl),
                );

                // Merge into existing class
                if let Some(&existing_idx) = class_map.get(&key) {
                    if let TypeKind::Class(ref mut existing) = result[existing_idx].kind {
                        merge_members(
                            &mut existing.members,
                            class_decl.members.clone(),
                            Declared::Later,
                        );
                    }
                    docs::merge_stated(&mut result[existing_idx].doc, &decl.doc);
                    continue;
                }

                // Merge into existing interface (promote to class)
                if let Some(&iface_idx) = iface_map.get(&key) {
                    // Replace the interface with this class, merging members
                    let mut new_class = class_decl.clone();
                    if let TypeKind::Interface(ref iface) = result[iface_idx].kind {
                        skip_call_signatures(iface, diag);
                        merge_members(
                            &mut new_class.members,
                            iface.members.clone(),
                            Declared::Earlier,
                        );
                        merge_parents(&mut new_class.extends, &iface.extends);
                        if new_class.type_params.is_empty() {
                            new_class.type_params = iface.type_params.clone();
                            new_class.body_scope = iface.body_scope;
                        }
                    }
                    let doc = docs::var_class_doc(&result[iface_idx].doc, &decl.doc);
                    result[iface_idx] = TypeDeclaration {
                        kind: TypeKind::Class(new_class),
                        module_context: decl.module_context.clone(),
                        doc,
                        scope_id: decl.scope_id,
                    };
                    class_map.insert(key.clone(), iface_idx);
                    iface_map.remove(&key);
                    continue;
                }

                let idx = result.len();
                class_map.insert(key, idx);
                result.push(decl);
            }
            TypeKind::Interface(iface_decl) => {
                let key = (
                    iface_decl.name.clone(),
                    decl.module_context.clone(),
                    container(&decl),
                );

                // Merge into existing class
                if let Some(&class_idx) = class_map.get(&key) {
                    if let TypeKind::Class(ref mut class) = result[class_idx].kind {
                        skip_call_signatures(iface_decl, diag);
                        merge_members(
                            &mut class.members,
                            iface_decl.members.clone(),
                            Declared::Later,
                        );
                        merge_parents(&mut class.extends, &iface_decl.extends);
                        if class.type_params.is_empty() {
                            class.type_params = iface_decl.type_params.clone();
                            class.body_scope = iface_decl.body_scope;
                        }
                    }
                    let doc = docs::var_class_doc(&decl.doc, &result[class_idx].doc);
                    result[class_idx].doc = doc;
                    continue;
                }

                // Merge into existing interface
                if let Some(&existing_idx) = iface_map.get(&key) {
                    if let TypeKind::Interface(ref mut existing) = result[existing_idx].kind {
                        merge_members(
                            &mut existing.members,
                            iface_decl.members.clone(),
                            Declared::Later,
                        );
                        // Construct signatures are overloads too.
                        existing
                            .construct
                            .splice(0..0, iface_decl.construct.iter().cloned());
                        for call in &iface_decl.call {
                            if !existing.call.iter().any(|c| c.sig.is_identical(&call.sig)) {
                                existing.call.push(call.clone());
                            }
                        }
                        merge_parents(&mut existing.extends, &iface_decl.extends);
                    }
                    docs::merge_stated(&mut result[existing_idx].doc, &decl.doc);
                    continue;
                }

                let idx = result.len();
                iface_map.insert(key, idx);
                result.push(decl);
            }
            _ => {
                result.push(decl);
            }
        }
    }

    result
}

/// An interface a class takes as its instance side keeps no call signature.
fn skip_call_signatures(
    iface: &crate::ir::InterfaceDecl,
    diag: &mut crate::util::diagnostics::DiagnosticCollector,
) {
    for _ in &iface.call {
        members::skip_call_signature(&iface.name, diag);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ir::{
        ClassDecl, GetterMember, InterfaceClassification, InterfaceDecl, Member, MethodMember,
        ModuleContext, TypeDeclaration, TypeKind, TypeRef, Width,
    };
    use crate::parse::scope::ScopeId;
    use std::rc::Rc;

    fn method(name: &str) -> Member {
        Member::Method(MethodMember {
            name: name.to_string(),
            js_name: name.to_string(),
            type_params: vec![],
            params: vec![],
            return_type: TypeRef::Void,
            optional: false,
            doc: None,
            throws: crate::ir::Throws::None,
            body_scope: ScopeId::DUMMY,
        })
    }

    fn getter(name: &str) -> Member {
        Member::Getter(GetterMember {
            scope: ScopeId::DUMMY,
            js_name: name.to_string(),
            type_ref: TypeRef::String,
            optional: false,
            doc: None,
            throws: crate::ir::Throws::None,
        })
    }

    /// Helper for building a top-level `TypeDeclaration` with the given kind
    /// and module context. Defaults exported=true and scope=root for tests
    /// that don't care about those fields.
    fn decl(kind: TypeKind, ctx: ModuleContext) -> TypeDeclaration {
        TypeDeclaration {
            kind,
            module_context: ctx,
            doc: None,
            scope_id: ScopeId(0),
        }
    }

    fn iface(name: &str, members: Vec<Member>) -> InterfaceDecl {
        InterfaceDecl {
            construct: Vec::new(),
            call: Vec::new(),
            name: name.to_string(),
            js_name: name.to_string(),
            type_params: vec![],
            extends: vec![],
            members,
            classification: InterfaceClassification::ClassLike,
            body_scope: ScopeId::DUMMY,
        }
    }

    fn class(name: &str, members: Vec<Member>) -> ClassDecl {
        ClassDecl {
            name: name.to_string(),
            js_name: name.to_string(),
            type_params: vec![],
            extends: Vec::new(),
            is_abstract: false,
            members,
            body_scope: ScopeId::DUMMY,
        }
    }

    fn module(spec: &str) -> ModuleContext {
        ModuleContext::Module(Rc::from(spec))
    }

    fn overload(name: &str, ty: TypeRef) -> Member {
        let Member::Method(mut m) = method(name) else {
            unreachable!()
        };
        m.params = vec![crate::ir::Param {
            name: "x".to_string(),
            js_name: None,
            type_ref: ty,
            optional: false,
            variadic: false,
            slice_mode: None,
        }];
        Member::Method(m)
    }

    fn param_types(members: &[Member]) -> Vec<(&str, &TypeRef)> {
        members
            .iter()
            .filter_map(|m| match m {
                Member::Method(m) => Some((m.name.as_str(), &m.params[0].type_ref)),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn test_merge_members_dedup() {
        let mut base = vec![method("read"), method("write"), getter("name")];
        let incoming = vec![getter("name"), method("end")];
        merge_members(&mut base, incoming, Declared::Later);

        // The getter is replaced in place, end is appended
        assert_eq!(base.len(), 4);
        assert!(matches!(&base[0], Member::Method(m) if m.name == "read"));
        assert!(matches!(&base[1], Member::Method(m) if m.name == "write"));
        assert!(matches!(&base[2], Member::Getter(g) if g.js_name == "name"));
        assert!(matches!(&base[3], Member::Method(m) if m.name == "end"));
    }

    #[test]
    fn test_merge_members_later_overloads_accumulate() {
        let mut base = vec![
            overload("m", TypeRef::String),
            overload("m", TypeRef::Number),
            overload("n", TypeRef::String),
        ];
        let incoming = vec![
            overload("m", TypeRef::Boolean),
            overload("n", TypeRef::Number),
        ];
        merge_members(&mut base, incoming, Declared::Later);
        assert_eq!(
            param_types(&base),
            vec![
                ("m", &TypeRef::Boolean),
                ("m", &TypeRef::String),
                ("m", &TypeRef::Number),
                ("n", &TypeRef::Number),
                ("n", &TypeRef::String),
            ]
        );
    }

    #[test]
    fn test_merge_members_earlier_overloads_go_last() {
        let mut base = vec![
            overload("a", TypeRef::String),
            overload("m", TypeRef::String),
        ];
        let incoming = vec![
            overload("m", TypeRef::Number),
            overload("m", TypeRef::Boolean),
            overload("z", TypeRef::Number),
            overload("z", TypeRef::Boolean),
        ];
        merge_members(&mut base, incoming, Declared::Earlier);
        assert_eq!(
            param_types(&base),
            vec![
                ("a", &TypeRef::String),
                ("m", &TypeRef::String),
                ("m", &TypeRef::Number),
                ("m", &TypeRef::Boolean),
                ("z", &TypeRef::Number),
                ("z", &TypeRef::Boolean),
            ]
        );
    }

    #[test]
    fn test_merge_members_constructors_and_statics_accumulate() {
        let ctor = |ty: TypeRef| {
            Member::Constructor(crate::ir::ConstructorMember {
                params: vec![crate::ir::Param {
                    name: "x".to_string(),
                    js_name: None,
                    type_ref: ty,
                    optional: false,
                    variadic: false,
                    slice_mode: None,
                }],
                scope: ScopeId::DUMMY,
                type_params: vec![],
                result: None,
                doc: None,
                throws: crate::ir::Throws::None,
            })
        };
        let mut base = vec![
            ctor(TypeRef::String),
            static_members(&[method("from")])[0].clone(),
        ];
        let incoming = vec![
            ctor(TypeRef::Number),
            static_members(&[method("from")])[0].clone(),
        ];
        merge_members(&mut base, incoming, Declared::Later);
        assert_eq!(
            base.iter().map(member_key).collect::<Vec<_>>(),
            vec![
                MemberKey::Constructor,
                MemberKey::Constructor,
                MemberKey::StaticMethod("from".into()),
                MemberKey::StaticMethod("from".into()),
            ]
        );
    }

    #[test]
    fn test_merge_members_no_overlap() {
        let mut base = vec![method("foo")];
        let incoming = vec![method("bar")];
        merge_members(&mut base, incoming, Declared::Later);
        assert_eq!(base.len(), 2);
    }

    #[test]
    fn test_merge_members_getter_and_method_coexist() {
        // ProtoGetter and Proto are different keys — both survive
        let mut base = vec![getter("data")];
        let incoming = vec![method("data")];
        merge_members(&mut base, incoming, Declared::Later);
        assert_eq!(base.len(), 2);
        assert!(matches!(&base[0], Member::Getter(g) if g.js_name == "data"));
        assert!(matches!(&base[1], Member::Method(m) if m.name == "data"));
    }

    // ─── merge_class_pairs ──────────────────────────────────────────────

    #[test]
    fn test_merge_class_pairs_interface_and_interface_same_context() {
        // Same name + same context (both global) → merge members.
        let a = decl(
            TypeKind::Interface(iface("Widget", vec![method("foo")])),
            ModuleContext::Global,
        );
        let b = decl(
            TypeKind::Interface(iface("Widget", vec![method("bar")])),
            ModuleContext::Global,
        );
        let merged = merge_class_pairs(vec![a, b], |d| d.scope_id, &mut Default::default());
        assert_eq!(merged.len(), 1);
        let TypeKind::Interface(merged_iface) = &merged[0].kind else {
            panic!("expected merged interface");
        };
        assert_eq!(merged_iface.members.len(), 2);
    }

    #[test]
    fn test_merge_class_pairs_interface_and_class_same_context() {
        // var X: { new(...) } + interface X { ... } pattern: interface gets
        // promoted into the class, members merged.
        let iface_decl = decl(
            TypeKind::Interface(iface("Widget", vec![method("read")])),
            ModuleContext::Global,
        );
        let class_decl = decl(
            TypeKind::Class(class("Widget", vec![method("write")])),
            ModuleContext::Global,
        );
        let merged = merge_class_pairs(
            vec![iface_decl, class_decl],
            |d| d.scope_id,
            &mut Default::default(),
        );
        assert_eq!(merged.len(), 1);
        let TypeKind::Class(merged_class) = &merged[0].kind else {
            panic!("expected merged class");
        };
        assert_eq!(merged_class.members.len(), 2);
    }

    #[test]
    fn test_merge_class_pairs_puts_later_declarations_overloads_first() {
        let iface_decl = |ty| {
            decl(
                TypeKind::Interface(iface("Widget", vec![overload("m", ty)])),
                ModuleContext::Global,
            )
        };
        let class_decl = |ty| {
            decl(
                TypeKind::Class(class("Widget", vec![overload("m", ty)])),
                ModuleContext::Global,
            )
        };
        let members = |decls| {
            let merged = merge_class_pairs(decls, |d| d.scope_id, &mut Default::default());
            assert_eq!(merged.len(), 1);
            match &merged[0].kind {
                TypeKind::Class(c) => c.members.clone(),
                TypeKind::Interface(i) => i.members.clone(),
                _ => panic!("expected a class or interface"),
            }
        };
        let order = |members: &[Member]| -> Vec<TypeRef> {
            param_types(members)
                .into_iter()
                .map(|(_, ty)| ty.clone())
                .collect()
        };
        use TypeRef::{Boolean, Number, String};

        let merged = members(vec![
            iface_decl(String),
            iface_decl(Number),
            iface_decl(Boolean),
        ]);
        assert_eq!(order(&merged), vec![Boolean, Number, String]);
        let merged = members(vec![
            iface_decl(String),
            class_decl(Number),
            iface_decl(Boolean),
        ]);
        assert_eq!(order(&merged), vec![Boolean, Number, String]);
        let merged = members(vec![class_decl(String), iface_decl(Number)]);
        assert_eq!(order(&merged), vec![Number, String]);
    }

    #[test]
    fn test_merge_class_pairs_keeps_distinct_module_contexts() {
        // Regression guard for the email/cloudflare:email bug:
        //   global `interface EmailMessage { from; to }`
        // and
        //   declare module "cloudflare:email" { class EmailMessage { new(...) } }
        // share a JS name but live in different module contexts. They MUST
        // stay as two separate `TypeDeclaration`s — the global interface is
        // the receiver type for `SendEmail.send`/`reply`, the module-scoped
        // class carries the constructor.
        let global_iface = decl(
            TypeKind::Interface(iface("EmailMessage", vec![getter("from"), getter("to")])),
            ModuleContext::Global,
        );
        let module_class = decl(
            TypeKind::Class(class("EmailMessage", vec![method("constructor")])),
            module("cloudflare:email"),
        );

        let merged = merge_class_pairs(
            vec![global_iface, module_class],
            |d| d.scope_id,
            &mut Default::default(),
        );
        assert_eq!(
            merged.len(),
            2,
            "interface and class in different module contexts must not merge",
        );

        // Order is preserved by `merge_class_pairs` (stable insertion order),
        // so check both decls round-trip with their original kinds + contexts.
        assert!(matches!(merged[0].kind, TypeKind::Interface(ref i) if i.name == "EmailMessage"));
        assert_eq!(merged[0].module_context, ModuleContext::Global);
        assert!(matches!(merged[1].kind, TypeKind::Class(ref c) if c.name == "EmailMessage"));
        assert_eq!(merged[1].module_context, module("cloudflare:email"));
    }

    #[test]
    fn test_merge_class_pairs_class_and_class_same_context() {
        let a = decl(
            TypeKind::Class(class("Foo", vec![method("a")])),
            ModuleContext::Global,
        );
        let b = decl(
            TypeKind::Class(class("Foo", vec![method("b")])),
            ModuleContext::Global,
        );
        let merged = merge_class_pairs(vec![a, b], |d| d.scope_id, &mut Default::default());
        assert_eq!(merged.len(), 1);
        let TypeKind::Class(c) = &merged[0].kind else {
            panic!("expected merged class");
        };
        assert_eq!(c.members.len(), 2);
    }

    #[test]
    fn globals_merge_across_files() {
        let dir = std::env::temp_dir().join(format!("ts-gen-globals-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let a = dir.join("a.d.ts");
        let b = dir.join("b.d.ts");
        std::fs::write(
            &a,
            "interface Win { a(): void; } declare namespace N { interface S { x(): void; } }",
        )
        .unwrap();
        std::fs::write(
            &b,
            "interface Win { b(): void; } declare namespace N { interface S { y(): void; } interface B {} }",
        )
        .unwrap();
        let result = parse_dts_files(&[&a, &b], None);
        std::fs::remove_dir_all(&dir).unwrap();
        let (module, gctx) = result.unwrap();

        let members = |id| match &gctx.get_type(id).kind {
            TypeKind::Interface(i) => i.members.len(),
            other => panic!("expected an interface, got {other:?}"),
        };
        let wins = gctx.declarations(module.global_scope, "Win");
        assert_eq!(wins.len(), 1);
        assert_eq!(members(wins[0]), 2);
        assert_eq!(module.types.iter().filter(|&&id| id == wins[0]).count(), 1);

        let (file_a, file_b) = (module.file_scopes[0], module.file_scopes[1]);
        let s = gctx.resolve_path(file_b, "N.S").expect("N.S");
        assert_eq!(gctx.resolve_path(file_a, "N.S"), Some(s));
        assert_eq!(members(s), 2);
        assert!(gctx.resolve_path(file_a, "N.B").is_some());

        // Each file's globals are its exports.
        for (_, root) in &module.file_roots {
            let exports: Vec<_> = gctx.exports.entries(root.exports).collect();
            assert_eq!(exports, [("Win", "Win"), ("N", "N")]);
        }
    }

    #[test]
    fn function_declarations_are_overloads_of_one_function() {
        let dir = std::env::temp_dir().join(format!("ts-gen-overloads-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let a = dir.join("a.d.ts");
        let b = dir.join("b.d.ts");
        std::fs::write(
            &a,
            "declare function f(x: string): void;
             declare function f(x: ArrayBuffer): void;
             declare namespace N { function g(x: string): void; function g(x: number): void; }",
        )
        .unwrap();
        std::fs::write(&b, "declare function f(x: number): void;").unwrap();
        let result = parse_dts_files(&[&a, &b], None);
        std::fs::remove_dir_all(&dir).unwrap();
        let (module, gctx) = result.unwrap();

        let param_types = |path: &str| {
            let ids = gctx.declarations(module.global_scope, path);
            let id = match ids {
                [id] => *id,
                _ => gctx.resolve_path(module.global_scope, path).expect(path),
            };
            let TypeKind::Function(f) = &gctx.get_type(id).kind else {
                panic!("{path} is a function");
            };
            std::iter::once(&f.params)
                .chain(f.overloads.iter().map(|o| &o.params))
                .map(|params| params[0].type_ref.clone())
                .collect::<Vec<_>>()
        };
        assert_eq!(
            param_types("f"),
            [
                TypeRef::String,
                TypeRef::ident("ArrayBuffer"),
                TypeRef::Number
            ]
        );
        assert_eq!(param_types("N.g"), [TypeRef::String, TypeRef::Number]);
    }

    #[test]
    fn constructor_interfaces_are_statics_across_files() {
        let class = "interface Arr { a(): void; }
            interface ArrConstructor { new (): Arr; isArr(x: any): boolean; }
            declare var Arr: ArrConstructor;";
        let added = "interface ArrConstructor { new (n: number): Arr; from(x: any): Arr; }
            interface Arr { b(): void; }";
        // Every file's construct signatures are overloads, the later file's
        // first, as a later block's precede an earlier one's within one file.
        for (i, (sources, ctor_params)) in [([class, added], [1, 0]), ([added, class], [0, 1])]
            .iter()
            .enumerate()
        {
            let dir = std::env::temp_dir().join(format!("ts-gen-ctor-{}-{i}", std::process::id()));
            std::fs::create_dir_all(&dir).unwrap();
            let paths: Vec<_> = sources
                .iter()
                .enumerate()
                .map(|(n, src)| {
                    let path = dir.join(format!("{n}.d.ts"));
                    std::fs::write(&path, src).unwrap();
                    path
                })
                .collect();
            let result = parse_dts_files(&paths, None);
            std::fs::remove_dir_all(&dir).unwrap();
            let (module, gctx) = result.unwrap();

            let arrs = gctx.declarations(module.global_scope, "Arr");
            assert_eq!(arrs.len(), 1, "{i}");
            let TypeKind::Class(arr) = &gctx.get_type(arrs[0]).kind else {
                panic!("{i}: Arr is a class");
            };
            let ctors: Vec<usize> = arr
                .members
                .iter()
                .filter_map(|m| match m {
                    Member::Constructor(c) => Some(c.params.len()),
                    _ => None,
                })
                .collect();
            assert_eq!(ctors, ctor_params, "{i}");
            let mut members: Vec<String> = arr
                .members
                .iter()
                .filter(|m| !matches!(m, Member::Constructor(_)))
                .map(|m| match m {
                    Member::StaticMethod(m) => format!("static {}", m.js_name),
                    Member::Method(m) => m.js_name.clone(),
                    other => panic!("{i}: {other:?}"),
                })
                .collect();
            members.sort();
            assert_eq!(members, ["a", "b", "static from", "static isArr"], "{i}");
            let ctor_interfaces = module.types.iter().filter(|&&id| {
                matches!(&gctx.get_type(id).kind, TypeKind::Interface(i) if i.name == "ArrConstructor")
            });
            assert_eq!(ctor_interfaces.count(), 0, "{i}");
        }
    }

    #[test]
    fn constructor_vars_bind_from_their_own_scope() {
        let types =
            "interface FooCtor { new (): N.Foo; readonly prototype: N.Foo; create(): N.Foo; }
            declare namespace N { interface Foo { go(): void; } }
            declare namespace R { interface Q { q(): void; } }
            interface G { g(): void; }
            interface GCtor { new (): G; readonly prototype: G; }
            interface WCtor { new (): W; readonly prototype: W; make(): W; }
            interface W { w(): void; }
            declare module \"m\" { const W: WCtor; }";
        let vars = "export {};
            declare global {
              namespace N { var Foo: FooCtor; }
              namespace R { var Q: { prototype: Q; new (): Q }; }
              var G: GCtor;
            }";
        for (i, sources) in [[types, vars], [vars, types]].iter().enumerate() {
            let dir =
                std::env::temp_dir().join(format!("ts-gen-ctor-vars-{}-{i}", std::process::id()));
            std::fs::create_dir_all(&dir).unwrap();
            let paths: Vec<_> = sources
                .iter()
                .enumerate()
                .map(|(n, src)| {
                    let path = dir.join(format!("{n}.d.ts"));
                    std::fs::write(&path, src).unwrap();
                    path
                })
                .collect();
            let result = parse_dts_files(&paths, None);
            std::fs::remove_dir_all(&dir).unwrap();
            let (module, gctx) = result.unwrap();

            let members = |id| -> Vec<String> {
                let TypeKind::Class(c) = &gctx.get_type(id).kind else {
                    panic!("{i}: {:?} is a class", gctx.get_type(id).kind);
                };
                c.members
                    .iter()
                    .map(|m| match m {
                        Member::Constructor(_) => "new".into(),
                        Member::StaticMethod(m) => format!("static {}", m.js_name),
                        Member::Method(m) => m.js_name.clone(),
                        other => panic!("{i}: {other:?}"),
                    })
                    .collect()
            };
            let class = |path| members(gctx.resolve_path(module.global_scope, path).expect(path));
            assert_eq!(class("N.Foo"), ["new", "static create", "go"], "{i}");
            assert_eq!(class("R.Q"), ["new", "q"], "{i}");
            assert_eq!(class("G"), ["new", "g"], "{i}");
            let m = gctx.ambient_module_scopes["m"][0];
            let w = gctx.declarations(m, "W");
            assert_eq!(w.len(), 1, "{i}");
            assert_eq!(members(w[0]), ["new", "static make"], "{i}");
            // The global `W` has no var of its own, so it stays an interface.
            let global_w = gctx.resolve_path(module.global_scope, "W").unwrap();
            assert!(
                matches!(gctx.get_type(global_w).kind, TypeKind::Interface(_)),
                "{i}"
            );

            let mut stack = module.types.clone();
            while let Some(id) = stack.pop() {
                match &gctx.get_type(id).kind {
                    TypeKind::Interface(iface) => {
                        assert!(
                            !iface.name.ends_with("Ctor"),
                            "{i}: {} is emitted",
                            iface.name
                        )
                    }
                    TypeKind::Variable(v) => panic!("{i}: var {} is emitted", v.js_name),
                    TypeKind::Namespace(ns) => stack.extend(&ns.declarations),
                    _ => {}
                }
            }
        }
    }

    #[test]
    fn instance_interface_collapses_into_module_class_across_files() {
        let iface = "interface Email { readonly from: string; }";
        let module = "declare module \"m\" {
              let _Email: { new (): Email };
              export { _Email as Email };
            }
            interface Email { readonly to: string; }";
        for (i, sources) in [[iface, module], [module, iface]].iter().enumerate() {
            let dir =
                std::env::temp_dir().join(format!("ts-gen-split-class-{}-{i}", std::process::id()));
            std::fs::create_dir_all(&dir).unwrap();
            let paths: Vec<_> = sources
                .iter()
                .enumerate()
                .map(|(n, src)| {
                    let path = dir.join(format!("{n}.d.ts"));
                    std::fs::write(&path, src).unwrap();
                    path
                })
                .collect();
            let result = parse_dts_files(&paths, None);
            std::fs::remove_dir_all(&dir).unwrap();
            let (module, gctx) = result.unwrap();

            let email = gctx.resolve_path(module.global_scope, "Email").unwrap();
            let decl = gctx.get_type(email);
            assert!(
                matches!(decl.module_context, crate::ir::ModuleContext::Module(_)),
                "{i}"
            );
            let TypeKind::Class(class) = &decl.kind else {
                panic!("{i}: Email is a class");
            };
            let mut members: Vec<String> = class
                .members
                .iter()
                .map(|m| match m {
                    Member::Constructor(_) => "new".into(),
                    Member::Getter(g) => g.js_name.clone(),
                    other => panic!("{i}: {other:?}"),
                })
                .collect();
            members.sort();
            assert_eq!(members, ["from", "new", "to"], "{i}");
            assert!(!module.types.iter().any(|&id| matches!(
                &gctx.get_type(id).kind,
                TypeKind::Interface(iface) if iface.name == "Email"
            )));
        }
    }

    #[test]
    fn instance_interface_wins_over_construct_return_across_files() {
        let iface = "interface Bar { a(): void; }";
        let var = "declare var Bar: { new (): Baz; prototype: Bar };
            interface Baz { z(): void; }";
        let one_file = format!("{iface}\n{var}");
        for (i, sources) in [vec![iface, var], vec![var, iface], vec![one_file.as_str()]]
            .iter()
            .enumerate()
        {
            let dir =
                std::env::temp_dir().join(format!("ts-gen-ctor-ret-{}-{i}", std::process::id()));
            std::fs::create_dir_all(&dir).unwrap();
            let paths: Vec<_> = sources
                .iter()
                .enumerate()
                .map(|(n, src)| {
                    let path = dir.join(format!("{n}.d.ts"));
                    std::fs::write(&path, src).unwrap();
                    path
                })
                .collect();
            let result = parse_dts_files(&paths, None);
            std::fs::remove_dir_all(&dir).unwrap();
            let (module, gctx) = result.unwrap();

            let bars = gctx.declarations(module.global_scope, "Bar");
            assert_eq!(bars.len(), 1, "{i}");
            let TypeKind::Class(bar) = &gctx.get_type(bars[0]).kind else {
                panic!("{i}: Bar is a class");
            };
            assert!(bar.extends.is_empty(), "{i}");
            let mut members: Vec<String> = bar
                .members
                .iter()
                .map(|m| match m {
                    Member::Constructor(_) => "new".into(),
                    Member::Method(m) => m.js_name.clone(),
                    other => panic!("{i}: {other:?}"),
                })
                .collect();
            members.sort();
            assert_eq!(members, ["a", "new"], "{i}");
        }
    }

    /// The class `name` declares at the top of `src`: its type parameters,
    /// its parent and its members, constructors as `new`.
    fn merged_class(src: &str, name: &str) -> (Vec<String>, Option<TypeRef>, Vec<String>) {
        let (module, gctx) = crate::parse_source(src, None).unwrap();
        let id = gctx.scopes.get(module.global_scope).get(name).unwrap();
        let TypeKind::Class(class) = &gctx.get_type(id).kind else {
            panic!("{name} is a class in {src}");
        };
        let type_params = class.type_params.iter().map(|p| p.name.clone()).collect();
        let parent = class.extends.first().map(|h| h.type_ref.clone());
        let members = class
            .members
            .iter()
            .map(|m| match m {
                Member::Constructor(_) => "new".to_string(),
                Member::Getter(g) => g.js_name.clone(),
                Member::Method(m) => m.js_name.clone(),
                other => panic!("unexpected member {other:?}"),
            })
            .collect();
        (type_params, parent, members)
    }

    #[test]
    fn split_interface_merges_with_its_var_in_any_order() {
        // `lib.dom.d.ts` writes `MessageEvent` and `ReadableStream` as two
        // blocks around the var.
        let var = "declare var ME: { prototype: ME; new <T>(type: string): ME<T>; };";
        let blocks = [
            "interface ME<T = any> extends Ev { readonly data: T; }",
            "interface ME<T = any> { more(): void; }",
            "interface ME<T = any> { last(): void; }",
        ];
        for blocks in [&blocks[..1], &blocks[..2], &blocks[..]] {
            for at in 0..=blocks.len() {
                let mut decls = blocks.to_vec();
                decls.insert(at, var);
                let src = format!("interface Ev {{}} {}", decls.join(" "));
                let (type_params, parent, members) = merged_class(&src, "ME");
                assert_eq!(type_params, ["T"], "{src}");
                assert_eq!(parent, Some(TypeRef::ident("Ev")), "{src}");
                let expected = ["new", "data", "more", "last"];
                assert_eq!(members, expected[..=blocks.len()], "{src}");
            }
        }

        // The parent may come from a later block, and a constructor that
        // returns the class at an argument gives none.
        for src in [
            "declare var P: { prototype: P; new (): P; };
             interface P { a(): void; } interface P extends Ev { b(): void; } interface Ev {}",
            "interface P { a(): void; } declare var P: { prototype: P; new (): P; };
             interface P extends Ev { b(): void; } interface Ev {}",
        ] {
            let (type_params, parent, members) = merged_class(src, "P");
            assert!(type_params.is_empty(), "{src}");
            assert_eq!(parent, Some(TypeRef::ident("Ev")), "{src}");
            assert_eq!(members, ["new", "a", "b"], "{src}");
        }
        let src = "interface RS<R = any> { readonly locked: boolean; }
             declare var RS: { prototype: RS; new (a: string): RS<string>; };
             interface RS<R = any> { values(): void; }";
        let (type_params, parent, members) = merged_class(src, "RS");
        assert_eq!(type_params, ["R"], "{src}");
        assert_eq!(parent, None, "{src}");
        assert_eq!(members, ["new", "locked", "values"], "{src}");
    }

    /// The doc of the class `name` declares in the global scope.
    fn class_doc(src: &str, name: &str) -> Option<String> {
        let (module, gctx) = parse_single_source(src, None).unwrap();
        let id = gctx.scopes.get(module.global_scope).get(name).unwrap();
        assert!(
            matches!(gctx.get_type(id).kind, TypeKind::Class(_)),
            "{src}"
        );
        gctx.get_type(id).doc.clone()
    }

    /// A class made from a constructor `var` and its instance interface has
    /// the interface's doc, or else the var's, however the two are paired.
    #[test]
    fn a_var_class_takes_its_interfaces_doc() {
        let shapes = [
            // A lib's `interface X` + `declare var X: { prototype: X; new(): X }`.
            (
                "/** I. */ interface X { a(): void; } /** V. */ declare var X: { prototype: X; new (): X };",
                "/** V. */ declare var X: { prototype: X; new (): X }; /** I. */ interface X { a(): void; }",
            ),
            // A var typed by a constructor interface, and its instance.
            (
                "/** I. */ interface X { a(): void; } interface XC { new (): X; } /** V. */ declare var X: XC;",
                "interface XC { new (): X; } /** V. */ declare var X: XC; /** I. */ interface X { a(): void; }",
            ),
        ];
        for (first, second) in shapes {
            for src in [first, second] {
                assert_eq!(class_doc(src, "X").as_deref(), Some("I."), "{src}");
                let src = src.replace("/** I. */ ", "");
                assert_eq!(class_doc(&src, "X").as_deref(), Some("V."), "{src}");
            }
        }
        // A module's var that a global interface is the instance of.
        let module = |iface: &str, var: &str| {
            format!(
                "{iface} interface Email {{ a(): void; }}
                declare module \"m\" {{
                    {var} let _Email: {{ new (): Email }};
                    export {{ _Email as Email }};
                }}"
            )
        };
        assert_eq!(
            class_doc(&module("/** I. */", "/** V. */"), "Email").as_deref(),
            Some("I.")
        );
        assert_eq!(
            class_doc(&module("", "/** V. */"), "Email").as_deref(),
            Some("V.")
        );
        assert_eq!(
            class_doc(&module("/** I. */", ""), "Email").as_deref(),
            Some("I.")
        );
    }

    #[test]
    fn instance_interfaces_absorb_across_files() {
        let iface = "interface Email { a(): void; }";
        let module = r#"declare module "m" {
                let _Email: { new (): Email };
                export { _Email as Email };
            }"#;
        let reopen = "interface Email { b(): void; }";
        for (i, sources) in [
            vec![iface, module],
            vec![&format!("{iface} {module}"), reopen],
        ]
        .iter()
        .enumerate()
        {
            let dir =
                std::env::temp_dir().join(format!("ts-gen-instance-{}-{i}", std::process::id()));
            std::fs::create_dir_all(&dir).unwrap();
            let paths: Vec<_> = sources
                .iter()
                .enumerate()
                .map(|(n, src)| {
                    let path = dir.join(format!("{n}.d.ts"));
                    std::fs::write(&path, src).unwrap();
                    path
                })
                .collect();
            let result = parse_dts_files(&paths, None);
            std::fs::remove_dir_all(&dir).unwrap();
            let (module, gctx) = result.unwrap();

            let id = gctx.scopes.get(module.global_scope).get("Email").unwrap();
            let TypeKind::Class(class) = &gctx.get_type(id).kind else {
                panic!("{i}: Email is a class");
            };
            assert_eq!(class.js_name, "Email", "{i}");
            let mut members: Vec<_> = class
                .members
                .iter()
                .filter_map(|m| match m {
                    Member::Method(m) => Some(m.js_name.as_str()),
                    _ => None,
                })
                .collect();
            members.sort();
            let expected: &[&str] = if i == 0 { &["a"] } else { &["a", "b"] };
            assert_eq!(members, expected, "{i}");
            let ifaces = module.types.iter().filter(|&&id| {
                matches!(&gctx.get_type(id).kind, TypeKind::Interface(i) if i.name == "Email")
            });
            assert_eq!(ifaces.count(), 0, "{i}");
        }
    }

    #[test]
    fn test_ambient_module_scope_and_export_names() {
        let src = r#"
            declare function _open(): void;
            declare module "a" {
                interface Private {}
                function _open(): void;
                export { _open as open, _open as start };
            }
            declare module "b" {
                export function _open(): void;
            }
        "#;
        let (module, gctx) = crate::parse_source(src, None).unwrap();

        // Each block declares its own `_open`, once; `a` exports it twice.
        // A module's scopes are its exports, then each block's own.
        let file_scope = module.file_scopes[0];
        let a_scope = gctx.ambient_module_scopes["a"][0];
        let a_block = gctx.ambient_module_scopes["a"][1];
        let b_scope = gctx.ambient_module_scopes["b"][0];
        let declared = |scope| {
            let ids = gctx.declarations(scope, "_open");
            assert_eq!(ids.len(), 1);
            gctx.get_type(ids[0]).module_context.clone()
        };
        assert_eq!(declared(module.global_scope), ModuleContext::Global);
        assert_eq!(declared(a_block), ModuleContext::Module("a".into()));
        assert_eq!(declared(b_scope), ModuleContext::Module("b".into()));
        let exports: Vec<_> = gctx.exports.entries(a_scope).collect();
        assert_eq!(exports, [("open", "_open"), ("start", "_open")]);

        // A block's unexported declaration is its own, not the module's.
        assert!(gctx.scopes.resolve(a_block, "Private").is_some());
        assert!(gctx.scopes.resolve(a_scope, "Private").is_none());
        assert!(gctx.scopes.resolve(file_scope, "Private").is_none());
    }

    #[test]
    fn test_named_constructor_interface_merges_into_class() {
        let src = r#"
            declare var Later: LaterConstructor;
            interface Codec { encode(input: string): string; }
            interface CodecConstructor {
                new (name: string): Codec;
                readonly prototype: Codec;
                readonly version: number;
                isCodec(value: unknown): boolean;
            }
            declare var Codec: CodecConstructor;
            interface LaterConstructor { new (): Later; }
            interface Later {}
            interface Factory { new (id: number): Codec; label: string; }
            declare const Ns: Ns;
            declare namespace Ns { interface Inner {} }
        "#;
        let (module, gctx) = crate::parse_source(src, None).unwrap();

        let find = |name: &str| {
            module
                .types
                .iter()
                .map(|&id| &gctx.get_type(id).kind)
                .find(|k| declaration_name(k).as_deref() == Some(name))
        };
        let member_keys =
            |members: &[Member]| -> Vec<MemberKey> { members.iter().map(member_key).collect() };

        let Some(TypeKind::Class(codec)) = find("Codec") else {
            panic!("Codec should be a class");
        };
        assert_eq!(
            member_keys(&codec.members),
            vec![
                MemberKey::Constructor,
                MemberKey::StaticGetter("version".into()),
                MemberKey::StaticMethod("is_codec".into()),
                MemberKey::Proto("encode".into()),
            ]
        );
        assert!(find("CodecConstructor").is_none());
        assert!(matches!(find("Later"), Some(TypeKind::Class(c)) if c.members.len() == 1));
        assert!(find("LaterConstructor").is_none());

        let Some(TypeKind::Interface(factory)) = find("Factory") else {
            panic!("Factory should stay an interface");
        };
        assert!(!factory
            .members
            .iter()
            .any(|m| matches!(m, Member::Constructor(_))));

        // A deferred var must not clobber a later same-named namespace.
        let file_scope = module.file_scopes[0];
        let ns = gctx.scopes.resolve(file_scope, "Ns").unwrap();
        assert!(matches!(gctx.get_type(ns).kind, TypeKind::Namespace(_)));
    }

    #[test]
    fn test_import_from_ambient_module_in_other_file() {
        let dir =
            std::env::temp_dir().join(format!("ts-gen-ambient-import-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let decls = dir.join("decls.d.ts");
        let user = dir.join("user.d.ts");
        std::fs::write(
            &decls,
            r#"declare module "node:x" { export type Id = string; export class Thing {} }"#,
        )
        .unwrap();
        std::fs::write(
            &user,
            r#"
                import { Id, Thing } from "node:x";
                export declare function useIt(id: Id, t: Thing): void;
            "#,
        )
        .unwrap();
        let (module, gctx) = parse_dts_files(&[&decls, &user], Some("mylib")).unwrap();
        std::fs::remove_dir_all(&dir).unwrap();

        let x_scope = gctx.ambient_module_scopes["node:x"][0];
        let user_scope = module.file_scopes[1];
        for name in ["Id", "Thing"] {
            let declared = gctx.scopes.get(x_scope).get(name);
            assert!(declared.is_some());
            assert_eq!(gctx.scopes.resolve(user_scope, name), declared);
        }
    }

    #[test]
    fn ambient_module_imports_resolve_from_their_file() {
        let dir = std::env::temp_dir().join(format!("ts-gen-ambient-dir-{}", std::process::id()));
        let pkg = dir.join("sub/node_modules/pkg");
        std::fs::create_dir_all(&pkg).unwrap();
        std::fs::write(pkg.join("index.d.ts"), "export type P = string;").unwrap();
        std::fs::write(dir.join("sub/rel.d.ts"), "export type R = number;").unwrap();
        let script = dir.join("sub/script.d.ts");
        std::fs::write(
            &script,
            r#"
                declare module "s" {
                    import { P } from "pkg";
                    import { R } from "./rel";
                    export * from "./rel";
                }
            "#,
        )
        .unwrap();
        let aug = dir.join("sub/aug.d.ts");
        std::fs::write(
            &aug,
            r#"
                export {};
                declare module "s" {
                    import { P as AugP } from "pkg";
                    import R2 = require("pkg");
                    export { P as AugP2 } from "pkg";
                }
            "#,
        )
        .unwrap();
        let result = parse_dts_files(&[&script, &aug], None);
        std::fs::remove_dir_all(&dir).unwrap();
        let (_, gctx) = result.unwrap();

        let [script_block, aug_block] = gctx.ambient_module_scopes["s"][1..] else {
            panic!("{:?}", gctx.ambient_module_scopes["s"]);
        };
        let p = gctx.scopes.get(script_block).get("P").unwrap();
        assert!(matches!(gctx.get_type(p).kind, TypeKind::TypeAlias(_)));
        assert!(gctx.scopes.get(script_block).get("R").is_none());
        for name in ["AugP", "R2"] {
            assert!(gctx.scopes.get(aug_block).get(name).is_none(), "{name}");
        }
        // The re-export is still declared, as an alias of its own rather
        // than "pkg"'s binding.
        let aug_p2 = gctx.scopes.get(aug_block).get("AugP2").unwrap();
        assert_ne!(aug_p2, p);

        let warnings: Vec<_> = gctx
            .diagnostics
            .diagnostics
            .iter()
            .map(|d| d.message.as_str())
            .filter(|m| m.contains("not permitted") || m.contains("relative module name"))
            .collect();
        let relative = "Import or export declaration in an ambient module declaration cannot \
                        reference module through relative module name.";
        let import = "Imports are not permitted in module augmentations. Consider moving them \
                      to the enclosing external module.";
        let export = "Exports and export assignments are not permitted in module augmentations.";
        assert_eq!(warnings, [relative, relative, import, import, export]);
    }

    #[test]
    fn export_map_binds_imports_to_the_exported_local() {
        let dir = std::env::temp_dir().join(format!("ts-gen-export-map-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let decls = dir.join("decls.d.ts");
        std::fs::write(
            &decls,
            r#"
                declare module "dep" {
                    class _Foo { bar(): void; }
                    export { _Foo as Foo };
                    export default class Def {}
                    function hidden(): void;
                }
                declare module "bare" {
                    class Open {}
                    export function also(): void;
                    function too(): void;
                }
                declare module "blocks" {
                    namespace ns { const v: number; export { v as w }; }
                    namespace ns { function after(): void; }
                }
                declare module "assigned" {
                    class S { s(): void; }
                    namespace S { class R { r(): void; } }
                    export = S;
                }
                declare module "defaulted" {
                    export default class Def {}
                    function helper(): void;
                }
                declare module "main" {
                    import { Foo } from "dep";
                    import Def from "dep";
                    import * as D from "dep";
                    import { Open, too } from "bare";
                    import { ns } from "blocks";
                    import { R } from "assigned";
                    import * as A from "assigned";
                    import { helper } from "defaulted";
                }
            "#,
        )
        .unwrap();
        let result = parse_dts_files(&[&decls], None);
        std::fs::remove_dir_all(&dir).unwrap();
        let (_, gctx) = result.unwrap();

        let dep = gctx.ambient_module_scopes["dep"][0];
        let bare = gctx.ambient_module_scopes["bare"][0];
        // Imports are the block's own.
        let main = gctx.ambient_module_scopes["main"][1];
        // `export { … }` / `export default` decide the block's exports.
        assert_eq!(gctx.exports.local_name(dep, "Foo"), Some("_Foo"));
        assert_eq!(gctx.exports.local_name(dep, "default"), Some("Def"));
        assert_eq!(gctx.exports.local_name(dep, "Def"), None);
        let exports = |scope| -> Vec<(&str, &str)> { gctx.exports.entries(scope).collect() };
        assert_eq!(exports(dep), [("Foo", "_Foo"), ("default", "Def")]);
        // Without one, every declaration is exported, `export` modifier or not.
        assert_eq!(
            exports(bare),
            [("also", "also"), ("Open", "Open"), ("too", "too")]
        );

        let name_of = |id| declaration_name(&gctx.get_type(id).kind);
        let resolve = |path: &str| gctx.resolve_path(main, path).and_then(name_of);
        assert_eq!(resolve("Foo").as_deref(), Some("_Foo"));
        assert_eq!(resolve("Def").as_deref(), Some("Def"));
        assert_eq!(resolve("D.Foo").as_deref(), Some("_Foo"));
        assert_eq!(resolve("D.default").as_deref(), Some("Def"));
        assert_eq!(resolve("D._Foo"), None, "a local is not an export");
        assert_eq!(resolve("Open").as_deref(), Some("Open"));
        assert_eq!(resolve("too").as_deref(), Some("too"));
        // The rule is per block: the second `namespace ns` exports `after`
        // although the first decides its exports explicitly.
        assert_eq!(resolve("ns.w").as_deref(), Some("v"));
        assert_eq!(resolve("ns.after").as_deref(), Some("after"));
        assert_eq!(resolve("ns.v"), None);
        // `export = S` makes the namespace merged with `S` the module.
        assert_eq!(resolve("R").as_deref(), Some("R"));
        assert_eq!(resolve("A.R").as_deref(), Some("R"));
        assert_eq!(resolve("A.default").as_deref(), Some("S"));
        // `export default class` is a declaration, not an export assignment.
        assert_eq!(resolve("helper").as_deref(), Some("helper"));
    }

    #[test]
    fn export_assigned_global_namespace_is_the_module() {
        let dir = std::env::temp_dir().join(format!("ts-gen-assigned-ns-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let decls = dir.join("decls.d.ts");
        std::fs::write(
            &decls,
            r#"
                declare module "m" {
                    export = Shared;
                }
                declare namespace Shared {
                    class Entry {}
                    function run(): void;
                }
                declare module "user" {
                    import { Entry } from "m";
                }
            "#,
        )
        .unwrap();
        let result = parse_dts_files(&[&decls], None);
        std::fs::remove_dir_all(&dir).unwrap();
        let (module, gctx) = result.unwrap();

        // Declared after the module, and still populated into it.
        let m_scope = gctx.ambient_module_scopes["m"][0];
        assert_eq!(gctx.exports.local_name(m_scope, "Entry"), Some("Entry"));
        assert_eq!(gctx.exports.local_name(m_scope, "run"), Some("run"));
        let contexts: Vec<_> = module
            .types
            .iter()
            .map(|&id| gctx.get_type(id))
            .filter(|d| !matches!(d.kind, TypeKind::Namespace(_)))
            .map(|d| d.module_context.clone())
            .collect();
        assert!(contexts
            .iter()
            .all(|c| *c == ModuleContext::Module("m".into())));
        assert!(!module
            .types
            .iter()
            .any(|&id| matches!(gctx.get_type(id).kind, TypeKind::Namespace(_))));

        let user = gctx.ambient_module_scopes["user"][1];
        let entry = gctx
            .resolve_path(user, "Entry")
            .map(|id| &gctx.get_type(id).kind);
        assert!(matches!(entry, Some(TypeKind::Class(_))));
    }

    #[test]
    fn export_assigned_global_namespace_limits() {
        let dir = std::env::temp_dir().join(format!("ts-gen-assigned-lim-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let files = [
            r#"
                declare namespace S { function one(): void; }
                declare module "m" { export = S; }
                declare module "second" { export = S; }
                declare namespace NS { function g(): void; }
                declare module "own" { class NS {} export = NS; }
                declare function f(): void;
                declare namespace f { function h(): void; }
                declare module "merged" { export = f; }
                interface C { a(): void; }
                declare var C: { prototype: C; new(): C };
                declare namespace C { function k(): void; }
                declare module "classlike" { export = C; }
            "#,
            r#"
                declare namespace S { class Two {} }
                declare namespace X { function x(): void; }
            "#,
            r#"declare module "late" { export = X; }"#,
        ];
        let paths: Vec<_> = files
            .iter()
            .enumerate()
            .map(|(i, src)| {
                let path = dir.join(format!("f{i}.d.ts"));
                std::fs::write(&path, src).unwrap();
                path
            })
            .collect();
        let result = parse_dts_files(&paths, None);
        std::fs::remove_dir_all(&dir).unwrap();
        let (module, gctx) = result.unwrap();

        // Where each declaration is emitted: a module, a global namespace,
        // or the global scope.
        let mut placed = std::collections::HashMap::new();
        for &id in &module.types {
            let d = gctx.get_type(id);
            if let TypeKind::Namespace(ns) = &d.kind {
                for &member in &ns.declarations {
                    let name = declaration_name(&gctx.get_type(member).kind).unwrap();
                    placed.insert(name, format!("namespace {}", ns.name));
                }
            } else {
                let at = match &d.module_context {
                    ModuleContext::Module(m) => format!("module {m}"),
                    ModuleContext::Global => "global".to_string(),
                };
                placed.insert(declaration_name(&d.kind).unwrap(), at);
            }
        }
        let place = |name: &str| placed[name].as_str();
        // A later file reopening an assigned namespace adds to the module.
        assert_eq!(place("one"), "module m");
        assert_eq!(place("Two"), "module m");
        // The module's own binding is what it assigns.
        assert_eq!(place("NS"), "module own");
        assert_eq!(place("g"), "namespace NS");
        // A merged function carries the value, so the namespace stays.
        assert_eq!(place("f"), "global");
        assert_eq!(place("h"), "namespace f");
        assert_eq!(place("k"), "namespace C");
        // An earlier file's namespace is already populated as a global.
        assert_eq!(place("x"), "namespace X");

        let exports = |m: &str| -> Vec<_> {
            gctx.exports
                .entries(gctx.ambient_module_scopes[m][0])
                .collect()
        };
        assert_eq!(exports("second"), [("default", "S")]);
        assert_eq!(exports("late"), [("default", "X")]);
    }

    #[test]
    fn default_exports_bind_by_default() {
        let dir = std::env::temp_dir().join(format!("ts-gen-default-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let decls = dir.join("decls.d.ts");
        std::fs::write(
            &decls,
            r#"
                declare module "a" { export default class C {} }
                declare module "b" { export default function f(): void; }
                declare module "c" { const v: string; export default v; }
                declare module "d" { export default later; function later(): void; }
                declare module "e" { namespace N { function x(): void; } export default N; }
                declare module "g" { interface I { a: string } namespace I { function y(): void; } export default I; }
                declare module "k" { enum E { A = 1 } namespace E { function y(): void; } export default E; }
                declare module "h" {
                    interface P { go(): void; }
                    const P: { new (): P; prototype: P };
                    namespace P { function z(): void; }
                    export default P;
                }
                declare module "u" { export default missing; }
            "#,
        )
        .unwrap();
        let result = parse_dts_files(&[&decls], None);
        std::fs::remove_dir_all(&dir).unwrap();
        let (_, gctx) = result.unwrap();

        // As in TypeScript, `export default x` exports every meaning of `x`,
        // so a namespace is the default with or without a value merged in.
        for (m, local) in [
            ("a", "C"),
            ("b", "f"),
            ("c", "v"),
            ("d", "later"),
            ("e", "N"),
            ("g", "I"),
            ("k", "E"),
            ("h", "P"),
        ] {
            let scope = gctx.ambient_module_scopes[m][0];
            assert_eq!(
                gctx.exports.local_name(scope, "default"),
                Some(local),
                "{m}"
            );
        }
        let u = gctx.ambient_module_scopes["u"][0];
        assert_eq!(gctx.exports.entries(u).count(), 0);
    }

    #[test]
    fn class_merges_are_per_scope() {
        let dir = std::env::temp_dir().join(format!("ts-gen-merge-scope-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let decls = dir.join("decls.d.ts");
        std::fs::write(
            &decls,
            r#"
                interface A { a(): void; }
                declare var A: { prototype: A; new(): A };
                interface B { b(): void; }
                interface BCtor { new(): B; readonly prototype: B; }
                declare var B: BCtor;
                declare module "z" {
                    interface A { x: string }
                    interface BCtor { y: string }
                    interface B { z: string }
                    const B: number;
                }
            "#,
        )
        .unwrap();
        let result = parse_dts_files(&[&decls], None);
        std::fs::remove_dir_all(&dir).unwrap();
        let (module, gctx) = result.unwrap();

        let globals: Vec<_> = module
            .types
            .iter()
            .map(|&id| gctx.get_type(id))
            .filter(|d| d.module_context == ModuleContext::Global)
            .collect();
        for name in ["A", "B"] {
            let class = globals.iter().find_map(|d| match &d.kind {
                TypeKind::Class(c) if c.name == name => Some(c),
                _ => None,
            });
            let class = class.unwrap_or_else(|| panic!("{name} is not a class"));
            assert!(
                class
                    .members
                    .iter()
                    .any(|m| matches!(m, crate::ir::Member::Constructor(_))),
                "{name} has no constructor"
            );
        }
        // The vars are the classes' constructors, not values of their own,
        // and `BCtor` is the class's static side rather than an interface.
        assert!(!globals
            .iter()
            .any(|d| matches!(&d.kind, TypeKind::Variable(_) | TypeKind::Interface(_))));
    }

    #[test]
    fn test_import_namespaces_between_ambient_modules() {
        let dir = std::env::temp_dir().join(format!("ts-gen-ambient-ns-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let decls = dir.join("decls.d.ts");
        std::fs::write(
            &decls,
            r#"
                declare module "a" {
                    export interface Opts {}
                    export namespace inner { type Deep = "p" | "q"; }
                }
                declare module "b" {
                    import { inner } from "a";
                    import * as A from "a";
                }
            "#,
        )
        .unwrap();
        let result = parse_dts_files(&[&decls], None);
        std::fs::remove_dir_all(&dir).unwrap();
        let (_, gctx) = result.unwrap();

        let b_scope = gctx.ambient_module_scopes["b"][1];
        let kind = |path: &str| {
            gctx.resolve_path(b_scope, path)
                .map(|id| &gctx.get_type(id).kind)
        };
        assert!(matches!(kind("inner.Deep"), Some(TypeKind::StringEnum(_))));
        assert!(matches!(kind("A.Opts"), Some(TypeKind::Interface(_))));
        assert!(matches!(
            kind("A.inner.Deep"),
            Some(TypeKind::StringEnum(_))
        ));
    }

    #[test]
    fn test_merge_class_pairs_two_modules_with_same_name() {
        // Same name, two distinct modules — should remain separate even
        // though both are non-global.
        let a = decl(
            TypeKind::Interface(iface("Connection", vec![method("a")])),
            module("module:foo"),
        );
        let b = decl(
            TypeKind::Interface(iface("Connection", vec![method("b")])),
            module("module:bar"),
        );
        let merged = merge_class_pairs(vec![a, b], |d| d.scope_id, &mut Default::default());
        assert_eq!(merged.len(), 2);
    }

    #[test]
    fn test_parse_errors_carry_source_location() {
        let source = "export interface A {\n  x: string;\n}\nexport declare function f(a: string: number): void;\n";
        let (_, gctx) = parse_single_source(source, Some("m")).unwrap();
        let diag = gctx
            .diagnostics
            .diagnostics
            .iter()
            .find(|d| d.message.starts_with("Parse error"))
            .expect("parse error diagnostic");
        assert_eq!(
            diag.message,
            "Parse error: Expected `,` or `)` but found `:`"
        );
        let loc = diag.location.as_ref().expect("parse error location");
        assert_eq!(loc.to_string(), "<input>:4:36");
        assert!(gctx.diagnostics.has_errors());
        assert!(gctx.diagnostics.render(false).contains(
            "\
  |
4 | export declare function f(a: string: number): void;
  |                                    ^ `,` or `)` expected
"
        ));
    }

    #[test]
    fn test_recoverable_parse_error_is_not_fatal() {
        let source = "export interface A { public x: string }\n";
        let (_, gctx) = parse_single_source(source, Some("m")).unwrap();
        assert!(gctx.diagnostics.has_warnings());
        assert!(!gctx.diagnostics.has_errors());
    }

    #[test]
    fn test_negative_literal_types() {
        let (module, gctx) =
            crate::parse_source("type A = -1; type B = -0.5; type C = -1n;", None).unwrap();
        let targets: Vec<TypeRef> = module
            .types
            .iter()
            .map(|id| match &gctx.get_type(*id).kind {
                TypeKind::TypeAlias(a) => a.target.clone(),
                other => panic!("expected alias, got {other:?}"),
            })
            .collect();
        assert_eq!(
            targets,
            [
                TypeRef::NumberLiteral(-1.0, Width::default()),
                TypeRef::NumberLiteral(-0.5, Width::default()),
                TypeRef::BigInt
            ]
        );
    }

    #[test]
    fn module_namespace_members_resolve_by_qualified_path() {
        let src = r#"
            export declare namespace Codes {
                type Region = "eu" | "us";
            }
        "#;
        let (module, gctx) = crate::parse_source(src, Some("m")).unwrap();
        let scope = module.file_scopes[0];
        let id = gctx
            .resolve_path(scope, "Codes.Region")
            .expect("Codes.Region resolves");
        // The populated declaration, not the phase-1 placeholder.
        match &gctx.get_type(id).kind {
            TypeKind::StringEnum(e) => assert_eq!(e.variants.len(), 2),
            other => panic!("expected a string enum, got {other:?}"),
        }
    }

    #[test]
    fn alias_named_constructor_vars_keep_the_alias() {
        let src = r#"
            interface Stub<T> { get(): T; }
            export type A<T> = Stub<T>;
            export declare const A: { new <T>(value: T): Stub<T> };
            export declare const B: { new (n: number): Stub<number> };
            export type B = Stub<number>;
        "#;
        let (module, gctx) = crate::parse_source(src, Some("m")).unwrap();
        let scope = module.file_scopes[0];
        for name in ["A", "B"] {
            let id = gctx.resolve_path(scope, name).unwrap();
            assert!(
                matches!(gctx.get_type(id).kind, TypeKind::TypeAlias(_)),
                "{name} resolves to its alias"
            );
            let constructs = module
                .types
                .iter()
                .find_map(|&id| match &gctx.get_type(id).kind {
                    TypeKind::Variable(v) if v.js_name == name => Some(&v.constructs),
                    _ => None,
                });
            let constructs = constructs.unwrap_or_else(|| panic!("{name} has a variable"));
            assert_eq!(constructs.len(), 1, "{name}");
        }
    }

    fn duplicate_warnings(gctx: &GlobalContext) -> Vec<String> {
        gctx.diagnostics
            .diagnostics
            .iter()
            .filter(|d| d.message.starts_with("Duplicate identifier"))
            .map(|d| match &d.location {
                Some(loc) => format!("{loc}: {}", d.message),
                None => d.message.clone(),
            })
            .collect()
    }

    /// The members of the one declaration of `name` among `module.types`.
    fn member_names(module: &Module, gctx: &GlobalContext, name: &str) -> Vec<String> {
        let decls: Vec<_> = module
            .types
            .iter()
            .map(|&id| &gctx.get_type(id).kind)
            .filter(|kind| declaration_name(kind).as_deref() == Some(name))
            .collect();
        assert_eq!(decls.len(), 1, "one declaration of {name}: {decls:?}");
        let members = match decls[0] {
            TypeKind::Interface(i) => &i.members,
            TypeKind::Class(c) => &c.members,
            other => panic!("{name} is not an interface or class: {other:?}"),
        };
        members
            .iter()
            .filter_map(|m| match m {
                Member::Getter(g) => Some(g.js_name.clone()),
                Member::Method(m) => Some(m.js_name.clone()),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn duplicate_type_declarations_keep_the_first() {
        let src = "type Dup = { a: number };\n\
                   interface Dup { b: string }\n\
                   interface First { b: string }\n\
                   type First = { a: { x: number } };\n\
                   declare class Two { a(): void }\n\
                   declare class Two { b(): void }\n\
                   type Prim = string;\n\
                   interface Prim { b: string }\n\
                   declare enum Color { Red = 0 }\n\
                   interface Color { x: number }\n\
                   declare var Ctor: { new (): Ctor };\n\
                   interface Ctor { i(): void }\n\
                   type Ctor = { a: number };\n";
        let (module, gctx) = parse_single_source(src, None).unwrap();
        assert_eq!(
            duplicate_warnings(&gctx),
            [
                "<input>:2:11: Duplicate identifier `Dup`: interface conflicts with the type \
                 alias `Dup` declared earlier, skipping it",
                "<input>:4:6: Duplicate identifier `First`: type alias conflicts with the \
                 interface `First` declared earlier, skipping it",
                "<input>:6:15: Duplicate identifier `Two`: class conflicts with the class \
                 `Two` declared earlier, skipping it",
                "<input>:8:11: Duplicate identifier `Prim`: interface conflicts with the type \
                 alias `Prim` declared earlier, skipping it",
                "<input>:10:11: Duplicate identifier `Color`: interface conflicts with the enum \
                 `Color` declared earlier, skipping it",
                "<input>:13:6: Duplicate identifier `Ctor`: type alias conflicts with the \
                 interface `Ctor` declared earlier, skipping it",
            ]
        );
        assert_eq!(member_names(&module, &gctx, "Dup"), ["a"]);
        assert_eq!(member_names(&module, &gctx, "First"), ["b"]);
        assert_eq!(member_names(&module, &gctx, "Two"), ["a"]);
        // The interface still makes the `var` a class, as the skipped alias
        // never took the name.
        assert_eq!(member_names(&module, &gctx, "Ctor"), ["i"]);
        // Nothing is hoisted out of the skipped alias.
        let names: Vec<_> = module
            .types
            .iter()
            .filter_map(|&id| declaration_name(&gctx.get_type(id).kind))
            .collect();
        assert_eq!(names, ["Dup", "First", "Two", "Prim", "Color", "Ctor"]);
        let scope = module.file_scopes[0];
        let resolved = |name| &gctx.get_type(gctx.resolve_path(scope, name).unwrap()).kind;
        assert!(matches!(resolved("Prim"), TypeKind::TypeAlias(_)));
        assert!(matches!(resolved("Color"), TypeKind::NumericEnum(_)));
    }

    #[test]
    fn allowed_merges_report_no_duplicates() {
        let src = r#"
            interface I { a: number }
            interface I { b: string }
            interface C1 { i(): void }
            declare class C1 { c(): void }
            declare class C2 { c(): void }
            interface C2 { i(): void }
            declare var V: { prototype: V; new (): V };
            interface V { v(): void }
            type A = { a: number };
            declare namespace A { function make(): A; }
            declare enum E { X }
            declare enum E { Y = 1 }
            declare namespace E { function parse(s: string): E; }
            declare class K {}
            declare namespace K { const k: number; }
            declare function f(): void;
            declare function f(n: number): void;
            declare namespace f { const g: number; }
            export type Stub = I;
            export declare const Stub: { new (): I };
        "#;
        let (module, gctx) = parse_single_source(src, Some("m")).unwrap();
        assert_eq!(duplicate_warnings(&gctx), Vec::<String>::new());
        assert_eq!(member_names(&module, &gctx, "I"), ["a", "b"]);
        assert_eq!(member_names(&module, &gctx, "C1"), ["c", "i"]);
        assert_eq!(member_names(&module, &gctx, "C2"), ["c", "i"]);
    }

    #[test]
    fn duplicate_type_declarations_across_files_keep_the_earlier() {
        let dir = std::env::temp_dir().join(format!("ts-gen-duplicates-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let a = dir.join("a.d.ts");
        let b = dir.join("b.d.ts");
        std::fs::write(
            &a,
            r#"
                type Dup = { a: number };
                interface Open { a: number }
                declare class Two { a(): void }
                declare module "m" {
                    export type Opts = { a: number };
                }
            "#,
        )
        .unwrap();
        std::fs::write(
            &b,
            r#"
                interface Dup { b: string }
                interface Open { b: string }
                declare class Two { b(): void }
                declare function use(d: Dup): void;
                declare module "m" {
                    export interface Opts { b: string }
                    export function make(): Opts;
                }
            "#,
        )
        .unwrap();
        let result = parse_dts_files(&[&a, &b], None);
        std::fs::remove_dir_all(&dir).unwrap();
        let (module, gctx) = result.unwrap();

        let warnings = duplicate_warnings(&gctx);
        assert_eq!(warnings.len(), 3, "{warnings:?}");
        for (warning, name) in warnings.iter().zip(["Dup", "Two", "Opts"]) {
            assert!(warning.contains("b.d.ts:"), "{warning}");
            assert!(warning.contains(&format!("`{name}`")), "{warning}");
        }
        assert_eq!(member_names(&module, &gctx, "Dup"), ["a"]);
        assert_eq!(member_names(&module, &gctx, "Open"), ["a", "b"]);
        assert_eq!(member_names(&module, &gctx, "Two"), ["a"]);

        // The later file's references reach the earlier declaration, not a
        // placeholder of the skipped one.
        let file_b = module.file_scopes[1];
        let dup = gctx.resolve_path(file_b, "Dup").unwrap();
        assert_eq!(gctx.declarations(module.global_scope, "Dup"), [dup]);
        let opts = gctx.declarations(gctx.ambient_modules["m"], "Opts");
        assert_eq!(opts.len(), 1);
        let TypeKind::Interface(i) = &gctx.get_type(opts[0]).kind else {
            panic!("expected the alias's interface");
        };
        assert!(!i
            .members
            .iter()
            .any(|m| matches!(m, Member::Getter(g) if g.js_name == "b")));
    }

    #[test]
    fn merged_namespaces_resolve_alongside_their_type() {
        for lib in [None, Some("m")] {
            let src = r#"
                export declare class Foo {}
                export declare namespace Foo { interface Options {} }
                export declare namespace Bar { type Mode = "on" | "off"; }
                export declare function Bar(): void;
                export type Local = "l";
            "#;
            let src = if lib.is_some() {
                src.to_string()
            } else {
                src.replace("export ", "")
            };
            let (module, gctx) = crate::parse_source(&src, lib).unwrap();
            let scope = module.file_scopes[0];
            let kind = |path: &str| {
                gctx.resolve_path(scope, path)
                    .map(|id| &gctx.get_type(id).kind)
            };

            assert!(matches!(kind("Foo"), Some(TypeKind::Class(_))), "{lib:?}");
            assert!(
                matches!(kind("Foo.Options"), Some(TypeKind::Interface(_))),
                "{lib:?}"
            );
            assert!(
                matches!(kind("Bar"), Some(TypeKind::Function(_))),
                "{lib:?}"
            );
            assert!(
                matches!(kind("Bar.Mode"), Some(TypeKind::StringEnum(_))),
                "{lib:?}"
            );
            // A member lookup does not fall back to the enclosing scope.
            assert!(kind("Foo.Local").is_none(), "{lib:?}");
        }
    }

    #[test]
    fn imported_namespaces_resolve_qualified_members() {
        let dir = std::env::temp_dir().join(format!("ts-gen-import-ns-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("dep.d.ts"),
            r#"
                export declare namespace NS { type K = "a" | "b"; }
                export declare class Foo {}
                export declare namespace Foo { interface Options {} }
            "#,
        )
        .unwrap();
        let main = dir.join("main.d.ts");
        std::fs::write(
            &main,
            r#"import { NS, Foo as Bar } from "./dep"; import * as D from "./dep";"#,
        )
        .unwrap();
        let result = parse_dts_files(&[&main], Some("main"));
        std::fs::remove_dir_all(&dir).unwrap();

        let (module, gctx) = result.unwrap();
        let scope = module.file_scopes[0];
        let kind = |path: &str| {
            gctx.resolve_path(scope, path)
                .map(|id| &gctx.get_type(id).kind)
        };
        assert!(matches!(kind("NS.K"), Some(TypeKind::StringEnum(_))));
        assert!(matches!(kind("Bar"), Some(TypeKind::Class(_))));
        assert!(matches!(kind("Bar.Options"), Some(TypeKind::Interface(_))));
        assert!(matches!(kind("D.Foo"), Some(TypeKind::Class(_))));
        assert!(matches!(kind("D.NS.K"), Some(TypeKind::StringEnum(_))));
        assert!(matches!(
            kind("D.Foo.Options"),
            Some(TypeKind::Interface(_))
        ));
    }

    #[test]
    fn namespace_members_resolve_to_their_populated_declarations() {
        let src = r#"
            declare namespace N { type T = string; interface A { b: string } }
            declare namespace N { interface B {} }
        "#;
        let (module, gctx) = crate::parse_source(src, None).unwrap();
        let scope = module.file_scopes[0];
        let ns = module
            .types
            .iter()
            .find_map(|&id| match &gctx.get_type(id).kind {
                TypeKind::Namespace(ns) => Some(ns),
                _ => None,
            })
            .expect("namespace");
        let id = |path: &str| gctx.resolve_path(scope, path).expect(path);

        // Both blocks merge into one namespace holding the member ids.
        assert_eq!(ns.declarations, [id("N.T"), id("N.A"), id("N.B")]);
        match &gctx.get_type(id("N.T")).kind {
            TypeKind::TypeAlias(a) => assert_eq!(a.target, TypeRef::String),
            other => panic!("expected an alias, got {other:?}"),
        }
        match &gctx.get_type(id("N.A")).kind {
            TypeKind::Interface(i) => assert!(!i.members.is_empty()),
            other => panic!("expected an interface, got {other:?}"),
        }
        assert_eq!(gctx.scopes.resolve(ns.child_scope, "A"), Some(id("N.A")));
    }
}
