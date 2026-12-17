//! The names of the Rust output: what a declaration, a value and a member
//! are called where they are emitted, so that JS names converting alike
//! stay apart, and what a module's export list calls its declarations.

use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap, HashSet};

use proc_macro2::TokenStream;

use ts_gen_abi::ir::{is_builtin_name, Decl, JsEntries, Member, MemberKind};
use ts_gen_abi::resolve::Location;

use crate::names::{fn_ident, ident, At};
use crate::naming::{self, naming_priority, to_snake_case, LocalScope, Suffix};
use crate::overloads::js_name;
use crate::Gen;

/// The names wasm-bindgen's expansion of an import and the dictionary
/// helpers bind as parameters and locals, which a static in scope makes an
/// error at each (E0530). Renaming those can't help, so the static takes a
/// trailing underscore instead.
const BOUND_NAMES: &[&str] = &[
    "abi", "e", "idx", "inner", "js", "obj", "other", "s", "slice", "val", "value",
];

/// What a name of a scope is declared for.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Key {
    /// A type's property or method of a JS name.
    Member {
        is_static: bool,
        property: bool,
        js: String,
    },
    /// A function or static: its module, JS namespace and JS name.
    Value(Option<String>, Vec<String>, String),
}

impl Key {
    /// The key of the member `m` of a type: none for a constructor.
    pub(crate) fn member(m: &Member) -> Option<Key> {
        let property = match m.kind {
            MemberKind::Get(_) | MemberKind::Set(_) => true,
            MemberKind::Method(_) => false,
            MemberKind::New(_) => return None,
        };
        Some(Key::Member {
            is_static: m.is_static,
            property,
            js: js_name(m).to_string(),
        })
    }
}

/// A function's or accessor's name as it is spelled: a keyword takes a
/// trailing underscore.
pub(crate) fn public(name: &str) -> String {
    fn_ident(name).to_string()
}

/// Names the function or static `m` of `at`, which the Rust module
/// `module` declares and JS has in `namespace`.
fn value(
    gen: &Gen<'_>,
    m: &Member,
    at: &At<'_>,
    module: &[String],
    namespace: &[String],
    values: &mut Vec<Pending>,
) {
    let is_fn = matches!(m.kind, MemberKind::Method(_));
    for form in gen.forms(m, at) {
        let name = naming::ident_chars(&form.rust);
        let candidate = match is_fn {
            true => public(&name),
            false if BOUND_NAMES.contains(&name.as_str()) => format!("{name}_"),
            false => name,
        };
        let key = Key::Value(at.module.map(Into::into), namespace.to_vec(), form.js);
        values.push((module.to_vec(), key, candidate, is_fn));
    }
}

/// The names of one Rust scope: a type's extern block, or a module's
/// functions and statics. The declared names are chosen up front and held
/// until their bindings are emitted, so a derived name (`try_count`,
/// `set_data`) yields to a declared one and is numbered.
#[derive(Default)]
pub(crate) struct Scope {
    taken: RefCell<LocalScope>,
    bases: HashMap<Key, String>,
    setters: HashMap<Key, String>,
    /// The base a property named like a generated name had before it took
    /// its trailing underscore, which its setter follows.
    stems: HashMap<Key, String>,
    emitted: RefCell<HashSet<Key>>,
    /// The binding the type's `Display` reads, with its doc.
    display: RefCell<Option<(TokenStream, String)>>,
}

impl Scope {
    /// The scope of a type with `members`, where `generated` are the
    /// names its own API takes (`new`, `builder`, `build`).
    ///
    /// Instance members claim before statics, each in
    /// [`naming_priority`] order, then the setters' `set_` names. A
    /// property named like a generated name takes a trailing underscore,
    /// and a static named like an instance member takes `_static`.
    pub(crate) fn of_members<'m>(
        members: impl Iterator<Item = &'m Member> + Clone,
        generated: &[&str],
    ) -> Scope {
        let mut scope = Scope::default();
        let taken = scope.taken.get_mut();
        generated.iter().for_each(|name| {
            taken.claim(*name);
        });
        let mut keys: Vec<Key> = members.clone().filter_map(Key::member).collect();
        let order = |key: &Key| match key {
            Key::Member { is_static, js, .. } => {
                (*is_static, naming_priority(js, &naming::snake_ident(js)))
            }
            Key::Value(..) => (false, 0),
        };
        keys.sort_by_key(order);
        let mut instance = HashSet::new();
        for key in keys {
            let Key::Member {
                is_static,
                property,
                js,
            } = &key
            else {
                continue;
            };
            if scope.bases.contains_key(&key) {
                continue;
            }
            let mut snake = naming::snake_ident(js);
            if !is_static {
                instance.insert(snake.clone());
            } else if instance.contains(&snake) {
                snake.push_str("_static");
            }
            let base = match *property && generated.contains(&public(&snake).as_str()) {
                true => {
                    scope.stems.insert(key.clone(), snake.clone());
                    taken.declare(&format!("{snake}_"), Suffix::Snake)
                }
                false => taken.declare(&snake, Suffix::Snake),
            };
            taken.claim(public(&base));
            scope.bases.insert(key, base);
        }
        // Every setter that can keep `set_<base>` does before any is
        // numbered.
        let setters = members.filter(|m| matches!(m.kind, MemberKind::Set(_)));
        let setters: Vec<Key> = setters.filter_map(Key::member).collect();
        let mut numbered: Vec<(Key, String)> = Vec::new();
        for key in setters {
            if scope.setters.contains_key(&key) || numbered.iter().any(|(k, _)| *k == key) {
                continue;
            }
            let stem = scope.stems.get(&key).unwrap_or(&scope.bases[&key]);
            let setter = format!("set_{stem}");
            match taken.claim(setter.clone()) {
                true => drop(scope.setters.insert(key, setter)),
                false => numbered.push((key, setter)),
            }
        }
        for (key, setter) in numbered {
            let setter = taken.declare(&setter, Suffix::Snake);
            scope.setters.insert(key, setter);
        }
        let held = scope.bases.values().flat_map(|b| [b.clone(), public(b)]);
        let held: Vec<String> = held.chain(scope.setters.values().cloned()).collect();
        held.into_iter().for_each(|name| taken.reserve(name));
        scope
    }

    /// The name the bindings of `key` are named from, free for the first
    /// of them to declare.
    pub(crate) fn base(&self, key: &Key) -> Option<String> {
        let base = self.bases.get(key)?;
        let mut taken = self.taken.borrow_mut();
        taken.unreserve(base);
        taken.unreserve(&public(base));
        Some(base.clone())
    }

    /// The `set_` name of the property `key`, free for its setter.
    pub(crate) fn setter(&self, key: &Key) -> Option<String> {
        let setter = self.setters.get(key)?;
        self.taken.borrow_mut().unreserve(setter);
        Some(setter.clone())
    }

    /// Whether `key` isn't emitted yet: a redeclared static is emitted
    /// once.
    pub(crate) fn first(&self, key: &Key) -> bool {
        self.emitted.borrow_mut().insert(key.clone())
    }

    /// The binding `Display` calls, where the type has a `toString()`.
    pub(crate) fn display(&self) -> Option<(TokenStream, String)> {
        self.display.borrow_mut().take()
    }

    /// `candidate`, or where it is taken the next free numbering of it.
    pub(crate) fn declare(&self, candidate: &str) -> String {
        self.taken.borrow_mut().declare(candidate, Suffix::Snake)
    }
}

/// How the bindings of one variant of a member are named in their scope.
pub(crate) struct Naming<'n> {
    scope: &'n Scope,
    /// The JS name bound, where the member is bound under an exported one.
    pub(crate) js: Option<&'n str>,
    declared: RefCell<HashMap<String, String>>,
}

impl<'n> Naming<'n> {
    pub(crate) fn new(scope: &'n Scope, js: Option<&'n str>) -> Naming<'n> {
        Naming {
            scope,
            js,
            declared: RefCell::default(),
        }
    }

    /// The name of the binding that would be `candidate`, numbered where
    /// that is taken. A binding emitted under several configurations is
    /// named once.
    pub(crate) fn name(&self, candidate: &str) -> String {
        let mut declared = self.declared.borrow_mut();
        if let Some(name) = declared.get(candidate) {
            return name.clone();
        }
        let name = self.scope.declare(&public(candidate));
        declared.insert(candidate.to_string(), name.clone());
        name
    }

    /// `Display` for the type is `caller`'s string.
    pub(crate) fn display(&self, doc: &TokenStream, caller: &str) {
        let display = (doc.clone(), caller.to_string());
        self.scope.display.replace(Some(display));
    }

    /// The names of one binding per suffix: `candidate` for the bare one,
    /// and each other named from what that was declared as.
    pub(crate) fn names<'s>(
        &self,
        candidate: &str,
        suffixes: impl Iterator<Item = &'s str>,
    ) -> Vec<String> {
        let first = self.name(candidate);
        let named = suffixes.map(|suffix| match suffix.is_empty() {
            true => first.clone(),
            false => self.name(&format!("{first}{suffix}")),
        });
        named.collect()
    }
}

/// A function or static of a module as one of the names it is bound
/// under.
pub(crate) struct Form {
    /// The name it is named from in Rust, before the scope's numbering.
    pub(crate) rust: String,
    /// The JS name it binds.
    pub(crate) js: String,
}

/// The names the pass over the IR chooses before anything is emitted.
#[derive(Default)]
pub(crate) struct Names {
    /// The identifier of each type that isn't declared under its IR name.
    types: HashMap<Location, String>,
    /// The `pub mod` of each namespace its JS name doesn't give.
    mods: HashMap<Location, String>,
    /// The JS name a module exports a type under, where that isn't its
    /// own, and the one it exports a namespace under: a type and a
    /// namespace of one name are at one location.
    js: HashMap<Location, String>,
    mod_js: HashMap<Location, String>,
    /// The other names a module exports a type under, and a namespace.
    aliases: HashMap<Location, Vec<String>>,
    mod_aliases: HashMap<Location, Vec<String>>,
    /// The functions and statics of each Rust module.
    values: HashMap<Vec<String>, Scope>,
    /// The statics each Rust module declares.
    statics: HashMap<Vec<String>, Vec<String>>,
    empty: Scope,
}

/// A value still to be named: its Rust module, key, candidate name, and
/// whether it is a function.
type Pending = (Vec<String>, Key, String, bool);

/// A type a container declares: its Rust module, and how the container's
/// JS name ranks for the names of that module.
type Declared = (Vec<String>, u8, Location);

/// A Rust module segment as [`ident`] spells it, without `r#`, so two
/// names converting to one Rust identifier (`Super` and `super_`) share
/// one key.
fn mod_segment(name: &str) -> String {
    use syn::ext::IdentExt;
    ident(name).unraw().to_string()
}

impl Names {
    /// The names of what `gen` emits of `items`.
    pub(crate) fn build(gen: &Gen<'_>, items: &[Decl]) -> Names {
        let mut names = Names::default();
        let mut values = Vec::new();
        let mut by_depth: BTreeMap<usize, Vec<(&[Decl], At<'_>)>> = BTreeMap::new();
        by_depth.entry(0).or_default().push((items, At::default()));
        for d in items {
            if let Decl::Module(m) = d {
                let inner = At {
                    module: Some(&m.spec),
                    ns: Vec::new(),
                };
                let depth = names.rust_mod(gen, inner.module, &[]).len();
                by_depth.entry(depth).or_default().push((&m.items, inner));
            }
        }
        while let Some((depth, containers)) = by_depth.pop_first() {
            names.level(gen, depth, containers, &mut values, &mut by_depth);
        }
        let mut modules: BTreeMap<Vec<String>, Vec<(Key, String, bool)>> = BTreeMap::new();
        for (module, key, candidate, is_fn) in values {
            let named = modules.entry(module).or_default();
            if !named.iter().any(|(k, ..)| *k == key) {
                named.push((key, candidate, is_fn));
            }
        }
        for (module, mut named) in modules {
            let priority = |(key, candidate, _): &(Key, String, bool)| match key {
                Key::Value(.., js) => naming_priority(js, candidate.trim_end_matches('_')),
                Key::Member { .. } => 0,
            };
            named.sort_by_key(priority);
            let mut scope = Scope::default();
            for (key, candidate, is_fn) in named {
                let taken = scope.taken.get_mut();
                let name = taken.declare(&candidate, Suffix::Snake);
                taken.reserve(name.clone());
                if !is_fn {
                    names
                        .statics
                        .entry(module.clone())
                        .or_default()
                        .push(name.clone());
                }
                scope.bases.insert(key, name);
            }
            names.values.insert(module, scope);
        }
        names
    }

    /// Names every container at Rust module `depth` together so types and
    /// child modules that share a Rust module see each other before
    /// descending.
    fn level<'a>(
        &mut self,
        gen: &Gen<'_>,
        depth: usize,
        containers: Vec<(&'a [Decl], At<'a>)>,
        values: &mut Vec<Pending>,
        by_depth: &mut BTreeMap<usize, Vec<(&'a [Decl], At<'a>)>>,
    ) {
        let mut types = Vec::new();
        for (items, at) in &containers {
            // Only the top level of a `module` block has an export list.
            if at.module.is_some() && at.ns.is_empty() {
                self.exports(gen, items, at);
            }
            for d in *items {
                match d {
                    Decl::Class(c) => self.escaped(&c.name, at),
                    Decl::Enum(e) => self.escaped(&e.name, at),
                    Decl::Alias(a) => self.escaped(&a.name, at),
                    _ => {}
                }
            }
            let ns: Vec<String> = at.ns.iter().map(|s| s.to_string()).collect();
            let module = self.rust_mod(gen, at.module, &ns);
            let namespace = self.js_namespace(gen, at);
            let rank = match namespace.last() {
                Some(js) if !ns.is_empty() => naming_priority(js, &to_snake_case(js)),
                _ => 0,
            };
            for d in *items {
                let named = matches!(d, Decl::Class(_) | Decl::Enum(_) | Decl::Alias(_));
                let loc = d.name().filter(|_| named).map(|name| at.loc(name));
                if let Some(loc) = loc.filter(|loc| gen.surface.ty(loc).is_some()) {
                    types.push((module.clone(), rank, loc));
                }
            }
        }
        self.shared(types);
        let mut type_idents: HashMap<Vec<String>, HashSet<String>> = HashMap::new();
        for (items, at) in &containers {
            let ns: Vec<String> = at.ns.iter().map(|s| s.to_string()).collect();
            let module = self.rust_mod(gen, at.module, &ns);
            let idents = type_idents.entry(module).or_default();
            for d in *items {
                let named = matches!(d, Decl::Class(_) | Decl::Enum(_) | Decl::Alias(_));
                let Some(loc) = d.name().filter(|_| named).map(|name| at.loc(name)) else {
                    continue;
                };
                if gen.surface.ty(&loc).is_none() {
                    continue;
                }
                let own = self
                    .types
                    .get(&loc)
                    .map(String::as_str)
                    .unwrap_or(&loc.path[ns.len()]);
                idents.insert(mod_segment(own));
                for alias in self.aliases(&loc) {
                    idents.insert(mod_segment(alias));
                }
            }
        }
        // A module spelled as a type beside it (`interface listen` and
        // its `mod listen`) is numbered: both are types' names in Rust.
        let empty = HashSet::new();
        for (items, at) in &containers {
            let ns: Vec<String> = at.ns.iter().map(|s| s.to_string()).collect();
            let module = self.rust_mod(gen, at.module, &ns);
            let idents = type_idents.get(&module).unwrap_or(&empty);
            for d in *items {
                let child = match d {
                    Decl::Namespace(n) => Some(n.name.as_str()),
                    Decl::Enum(e)
                        if !e.members.is_empty()
                            && !items
                                .iter()
                                .any(|o| matches!(o, Decl::Namespace(n) if n.name == e.name)) =>
                    {
                        Some(e.name.as_str())
                    }
                    _ => None,
                };
                let Some(child) = child else { continue };
                let loc = at.loc(child);
                let inner: Vec<String> = ns.iter().cloned().chain([child.to_string()]).collect();
                let name = self
                    .rust_mod(gen, at.module, &inner)
                    .pop()
                    .unwrap_or_default();
                if idents.contains(&name) {
                    let numbered = (2..).map(|n| format!("{name}_{n}"));
                    let free = numbered.into_iter().find(|n| !idents.contains(n));
                    self.mods.insert(loc.clone(), free.unwrap_or(name));
                }
                if let Some(aliases) = self.mod_aliases.get_mut(&loc) {
                    for alias in aliases.iter_mut() {
                        let seg = mod_segment(alias);
                        if idents.contains(&seg) {
                            let numbered = (2..).map(|n| format!("{seg}_{n}"));
                            if let Some(free) = numbered.into_iter().find(|n| !idents.contains(n)) {
                                *alias = free;
                            }
                        }
                    }
                }
            }
        }
        for (items, at) in containers {
            let ns: Vec<String> = at.ns.iter().map(|s| s.to_string()).collect();
            let module = self.rust_mod(gen, at.module, &ns);
            let namespace = self.js_namespace(gen, &at);
            for d in items {
                match d {
                    Decl::Namespace(n) => {
                        by_depth
                            .entry(depth + 1)
                            .or_default()
                            .push((&n.items, at.inside(&n.name)));
                    }
                    Decl::Member(m) if !m.export => {
                        if gen
                            .surface
                            .value(&at.loc(m.kind.name().unwrap_or_default()))
                        {
                            value(gen, m, &at, &module, &namespace, values);
                        }
                    }
                    // An enum's statics are the functions of a module of its
                    // name.
                    Decl::Enum(e) => {
                        let Some(held) = gen.surface.ty(&at.loc(&e.name)) else {
                            continue;
                        };
                        let inner = at.inside(&e.name);
                        let ns: Vec<String> = inner.ns.iter().map(|s| s.to_string()).collect();
                        let module = self.rust_mod(gen, inner.module, &ns);
                        let namespace = self.js_namespace(gen, &inner);
                        for m in e.members.iter().filter(|m| held.keeps(m)) {
                            value(gen, m, &inner, &module, &namespace, values);
                        }
                    }
                    _ => {}
                }
            }
        }
    }

    /// Numbers the types of containers that share a Rust module, whose
    /// names differ only in case (`Connect` and `connect` are `mod
    /// connect`), where they are named alike. The name is the type's of
    /// the container spelled as the module, then of the first declared.
    fn shared(&mut self, mut types: Vec<Declared>) {
        types.sort_by_key(|(_, rank, _)| *rank);
        let mut modules: BTreeMap<&[String], Vec<&Location>> = BTreeMap::new();
        for (module, _, loc) in &types {
            modules.entry(module).or_default().push(loc);
        }
        for locs in modules.into_values() {
            let name = |names: &Names, loc: &Location| {
                let own = names.types.get(loc).or(loc.path.last()).cloned();
                own.unwrap_or_default()
            };
            let mut scope = LocalScope::default();
            for loc in &locs {
                let own = name(self, loc);
                for alias in self.aliases(loc) {
                    if *alias != own {
                        scope.claim(alias.clone());
                    }
                }
            }
            let mut again = Vec::new();
            for loc in locs {
                if !scope.claim(name(self, loc)) {
                    again.push(loc);
                }
            }
            for loc in again {
                let numbered = scope.declare(&name(self, loc), Suffix::Pascal);
                self.types.insert(loc.clone(), numbered);
            }
        }
    }

    /// A type the IR names past a built-in name (`Str_`) is declared
    /// under the name it escapes.
    fn escaped(&mut self, name: &str, at: &At<'_>) {
        if let Some(js) = name.strip_suffix('_').filter(|js| is_builtin_name(js)) {
            self.types.entry(at.loc(name)).or_insert(js.to_string());
        }
    }

    /// Names the types and namespaces of `items`, the top level of a
    /// `module` block, by its export list. A block's exports and locals
    /// are apart in JS and share one Rust module: the exported take their
    /// names, and a local takes a suffix where its name is taken.
    fn exports(&mut self, gen: &Gen<'_>, items: &[Decl], at: &At<'_>) {
        let public = |loc: &Location| {
            let mut names = gen.surface.exported_as(loc).to_vec();
            names.sort_by_key(|n| n == "default");
            names
        };
        let own_js = |loc: &Location| gen.symbols.js_path(loc.module.as_deref(), &loc.path);
        let own_js = |loc: &Location| own_js(loc).pop().unwrap_or_default();
        let (mut mods, mut types) = (LocalScope::default(), LocalScope::default());
        let (mut local_mods, mut local_types) = (Vec::new(), Vec::new());
        for d in items {
            let Some(name) = d.name() else { continue };
            let loc = at.loc(name);
            let exported = public(&loc);
            match d {
                Decl::Namespace(_) if gen.surface.namespace(&loc).is_none() => {}
                Decl::Namespace(_) => {
                    let own = own_js(&loc);
                    let named = exported.iter().find(|n| *n != "default");
                    if let Some(first) = exported.first().filter(|_| !exported.contains(&own)) {
                        self.mod_js.insert(loc.clone(), first.clone());
                    }
                    let Some(first) = named else {
                        if !local_mods.contains(&loc) {
                            local_mods.push(loc);
                        }
                        continue;
                    };
                    let name = match exported.contains(&own) {
                        true => to_snake_case(&own),
                        false => to_snake_case(first),
                    };
                    mods.claim(name.clone());
                    let others = exported.iter().filter(|n| *n != "default");
                    let aliases = self.mod_aliases.entry(loc.clone()).or_default();
                    for alias in others.map(|n| to_snake_case(n)) {
                        mods.claim(alias.clone());
                        if alias != name && !aliases.contains(&alias) {
                            aliases.push(alias);
                        }
                    }
                    self.mods.insert(loc, name);
                }
                Decl::Class(_) | Decl::Enum(_) | Decl::Alias(_) => {
                    if gen.surface.ty(&loc).is_none() {
                        continue;
                    }
                    if exported.is_empty() {
                        local_types.push(loc);
                        continue;
                    }
                    // One exported under its JS name is known by that.
                    let js = d.meta().attrs.js.rename();
                    let rust = match js.filter(|js| exported.iter().any(|n| n == js)) {
                        Some(js) => js.to_string(),
                        None => self.types.get(&loc).cloned().unwrap_or(name.to_string()),
                    };
                    types.claim(rust.clone());
                    let others = exported.iter().filter(|n| *n != "default" && **n != rust);
                    let others: Vec<String> = others.cloned().collect();
                    for other in &others {
                        types.claim(other.clone());
                    }
                    if exported[0] != own_js(&loc) && !exported.contains(&rust) {
                        self.js.insert(loc.clone(), exported[0].clone());
                    }
                    if rust != name {
                        self.types.insert(loc.clone(), rust);
                    }
                    self.aliases.insert(loc, others);
                }
                Decl::Member(_) | Decl::Module(_) => {}
            }
        }
        for loc in local_mods {
            let name = mods.declare(&to_snake_case(&own_js(&loc)), Suffix::Snake);
            self.mods.insert(loc, name);
        }
        for loc in local_types {
            let own = self.types.get(&loc).or(loc.path.last()).cloned();
            let own = own.unwrap_or_default();
            let name = types.declare(&own, Suffix::Pascal);
            if name != own {
                self.types.insert(loc, name);
            }
        }
    }

    /// The Rust module the declarations of `module` and `ns` are emitted
    /// in: a module by its specifier, unless it is the library itself, and
    /// each namespace by its JS name.
    pub(crate) fn rust_mod(
        &self,
        gen: &Gen<'_>,
        module: Option<&str>,
        ns: &[String],
    ) -> Vec<String> {
        let mut out = match module {
            Some(m) if Some(m) != gen.lib_name => naming::module_path(m),
            _ => Vec::new(),
        };
        let js = gen.symbols.js_path(module, ns);
        for (n, js) in js.iter().enumerate() {
            let loc = Location {
                module: module.map(Into::into),
                path: ns[..=n].to_vec(),
            };
            let seg = match self.mods.get(&loc) {
                Some(name) => name.clone(),
                None => to_snake_case(js),
            };
            out.push(mod_segment(&seg));
        }
        out
    }

    /// The JS namespace of what `at` declares.
    pub(crate) fn js_namespace(&self, gen: &Gen<'_>, at: &At<'_>) -> Vec<String> {
        let ns: Vec<String> = at.ns.iter().map(|s| s.to_string()).collect();
        let mut js = gen.symbols.js_path(at.module, &ns);
        let outer = ns.first().map(|first| Location {
            module: at.module.map(Into::into),
            path: vec![first.clone()],
        });
        if let Some(exported) = outer.and_then(|loc| self.mod_js.get(&loc)) {
            js[0] = exported.clone();
        }
        js
    }

    pub(crate) fn js(&self, loc: &Location) -> Option<&String> {
        self.js.get(loc)
    }

    pub(crate) fn ty(&self, loc: &Location) -> Option<&String> {
        self.types.get(loc)
    }

    /// The other names the module of the type at `loc` exports it under.
    pub(crate) fn aliases(&self, loc: &Location) -> &[String] {
        self.aliases.get(loc).map_or(&[], Vec::as_slice)
    }

    /// The other modules the namespace at `loc` is exported as.
    pub(crate) fn mod_aliases(&self, loc: &Location) -> &[String] {
        self.mod_aliases.get(loc).map_or(&[], Vec::as_slice)
    }

    /// The scope of the functions and statics of the Rust module `module`.
    pub(crate) fn values(&self, module: &[String]) -> &Scope {
        self.values.get(module).unwrap_or(&self.empty)
    }

    /// The identifiers of `params`, a parameter list of the Rust module
    /// `module`. One named like a static in scope, which a child module
    /// imports from its parent, takes a trailing underscore, and names
    /// converting alike are numbered.
    pub(crate) fn params<'p>(
        &self,
        module: &[String],
        params: impl Iterator<Item = &'p str>,
    ) -> Vec<syn::Ident> {
        let mut taken = LocalScope::default();
        params
            .map(|p| {
                use syn::ext::IdentExt;
                let mut name = ident(&to_snake_case(p)).unraw().to_string();
                if self.is_static(module, &name) {
                    name.push('_');
                }
                ident(&taken.declare(&name, Suffix::Param))
            })
            .collect()
    }

    /// Whether a static named `name` is in scope in the Rust module
    /// `module`: its own, or one a parent module declares.
    pub(crate) fn is_static(&self, module: &[String], name: &str) -> bool {
        let mut outer = (0..=module.len()).filter_map(|n| self.statics.get(&module[..n]));
        outer.any(|statics| statics.iter().any(|s| s == name))
    }
}

impl<'a> Gen<'a> {
    /// The names the function or static `m`, declared at `at`, is bound
    /// under: each its module exports it as, else its own. A default
    /// export has no name of its own, so it keeps the local one.
    pub(crate) fn forms(&self, m: &Member, at: &At<'_>) -> Vec<Form> {
        let own = js_name(m);
        let loc = at.loc(m.kind.name().unwrap_or_default());
        let mut exported = self.surface.exported_as(&loc).to_vec();
        exported.sort_by_key(|n| n == "default");
        let mut forms: Vec<Form> = Vec::new();
        for public in exported {
            let mut rust = to_snake_case(naming::rust_name(own, &public));
            if forms.iter().any(|f| f.rust == rust) {
                rust = to_snake_case(&public);
            }
            forms.push(Form { rust, js: public });
        }
        if forms.is_empty() {
            forms.push(Form {
                rust: to_snake_case(own),
                js: own.to_string(),
            });
        }
        forms
    }
}

#[cfg(test)]
mod tests {
    use ts_gen_abi::surface::Root;

    use crate::{rust, GenerateOptions};

    fn has(ir: &str, items: &[&str]) {
        let options = GenerateOptions::new().roots(vec![Root::Ir]);
        let out = rust(&format!("ir 1;\n{ir}"), &options);
        for item in items {
            assert!(out.contains(item), "no `{item}` in:\n{out}");
        }
    }

    #[test]
    fn a_static_named_like_an_instance_member_takes_static() {
        has(
            "class R { json(): str; static json(): str; }",
            &[
                "pub fn json(this: &R) -> String;",
                "js_name = \"json\")]\n    pub fn json_static() -> String;",
            ],
        );
    }

    #[test]
    fn a_derived_name_yields_to_a_declared_one() {
        has(
            "class C { count(): f64 throws; try_count(): f64 throws; }",
            &[
                "pub fn count(this: &C) -> f64;",
                "js_name = \"count\")]\n    pub fn try_count_2(this: &C) -> Result<f64, JsValue>;",
                "#[wasm_bindgen(method)]\n    pub fn try_count(this: &C) -> f64;",
            ],
        );
    }

    #[test]
    fn a_setter_whose_name_a_method_has_is_numbered() {
        has(
            "class D { get data(): f64; set data(v: f64); set_data(): f64; }",
            &[
                "#[wasm_bindgen(method, setter, js_name = \"data\")]\n    pub fn set_data_2(",
                "#[wasm_bindgen(method)]\n    pub fn set_data(this: &D) -> f64;",
            ],
        );
    }

    #[test]
    fn a_property_named_like_the_constructor_takes_an_underscore() {
        has(
            "class N { new(); get new(): f64; set new(v: f64); }",
            &[
                "pub fn new() -> N;",
                "#[wasm_bindgen(method, getter, js_name = \"new\")]\n    pub fn new_(this: &N) -> f64;",
                "#[wasm_bindgen(method, setter)]\n    pub fn set_new(this: &N, val: f64);",
            ],
        );
    }

    #[test]
    fn a_keyword_takes_an_underscore_its_derived_names_follow() {
        has(
            "class K { match(): future<Any>; }",
            &[
                "pub async fn match_(this: &K)",
                "pub fn match__promise(this: &K) -> Promise;",
            ],
        );
    }

    #[test]
    fn functions_converting_alike_are_numbered_the_exact_name_first() {
        has(
            "fooBar();\nfoo_bar();",
            &[
                "#[wasm_bindgen(js_name = \"fooBar\")]\n    pub fn foo_bar_2();",
                "pub fn foo_bar();",
            ],
        );
    }

    #[test]
    fn a_static_wasm_bindgen_binds_as_a_local_takes_an_underscore() {
        has(
            "get val(): f64;",
            &["#[wasm_bindgen(thread_local_v2, js_name = \"val\")]\n    pub static val_: f64;"],
        );
    }

    #[test]
    fn a_redeclared_static_is_emitted_once() {
        let options = GenerateOptions::new();
        let out = rust(
            "ir 1;\nnamespace N { get limit(): f64; }\nnamespace N { get limit(): f64; }",
            &options,
        );
        assert_eq!(out.matches("pub static limit").count(), 1, "{out}");
    }

    #[test]
    fn a_parameter_shadowing_a_static_or_another_is_respelled() {
        has(
            "get limit(): f64;\ntake(limit: f64, a_b: f64, aB: f64);",
            &["pub fn take(limit_: f64, a_b: f64, a_b2: f64);"],
        );
    }

    #[test]
    fn a_function_is_bound_under_each_name_its_module_exports() {
        has(
            "module \"m\" { make(); export { make, make as create }; }",
            &["pub fn make();", "pub fn create();"],
        );
    }

    #[test]
    fn a_namespace_is_named_by_its_first_export_the_rest_alias_it() {
        has(
            "module \"m\" { namespace _N { f(); } export { _N as N1, _N as N2 }; }",
            &[
                "#[wasm_bindgen(js_namespace = \"N1\")]\n            pub fn f();",
                "pub mod n2 {\n        pub use super::n1::*;\n    }",
            ],
        );
    }

    #[test]
    fn an_exported_type_keeps_its_name_and_a_local_yields_it() {
        has(
            "module \"m\" { class H {} class _Q {} use(h: H, q: _Q); export { _Q as H, use }; }",
            &[
                "js_name = \"H\")]\n        #[derive(Debug, Clone, PartialEq, Eq)]\n        pub type _Q;",
                "#[allow(dead_code)]\n    pub type H = _Q;",
                "pub type H2;",
                "#[wasm_bindgen(js_name = \"use\")]\n        pub fn use_(h: &H2, q: &_Q);",
            ],
        );
    }
    #[test]
    fn a_constructor_standing_outside_the_type_leaves_new_free() {
        has(
            "class S { @js(name = \"new\") static new_(): S; @js(new = SN) new(); }",
            &["(static_method_of = S)]\n    pub fn new() -> S;"],
        );
    }
    #[test]
    fn types_of_namespaces_sharing_a_module_are_numbered() {
        has(
            "interface Connect { get address(): Connect.Address; get port(): Connect.Port; }\n\
             connect(address: connect.Address): connect.Return;\n\
             namespace Connect { enum Address { Str(str); F64(f64); } enum Port { F64(f64); Bool(bool); } }\n\
             namespace connect { enum Address { Str(str); Bool(bool); } enum Return { Str(str); F64(f64); } }",
            &[
                "pub fn address(this: &Connect) -> connect::Address2;",
                "pub fn port(this: &Connect) -> connect::Port;",
                "pub fn connect_with_bool(address: bool) -> connect::Return;",
                "pub enum Address {\n        String(String),\n        Bool(bool),\n    }",
                "pub enum Address2 {\n        String(String),\n        F64(f64),\n    }",
            ],
        );
    }
    #[test]
    fn a_namespace_spelled_as_a_type_beside_it_is_numbered() {
        has(
            "interface listen { get port(): listen.Port; }\n\
             namespace listen { enum Port { F64(f64); Bool(bool); } }",
            &[
                "pub type listen;",
                "pub fn port(this: &listen) -> listen_2::Port;",
                "pub mod listen_2 {",
            ],
        );
    }
    #[test]
    fn a_namespace_spelled_as_a_type_in_a_shared_module_or_alias_is_numbered() {
        // Case-merged parent namespaces (`Outer` + `outer`).
        let out = rust(
            "ir 1;\n\
             namespace Outer { interface listen {} }\n\
             namespace outer { listen(p: listen.Port); namespace listen { enum Port { Str(str); F64(f64); } } }",
            &GenerateOptions::new().roots(vec![Root::Ir]),
        );
        assert!(out.contains("pub type listen;"), "{out}");
        assert!(out.contains("pub mod listen_2 {"), "{out}");
        assert!(!out.contains("pub mod listen {"), "{out}");

        // `--lib-name` flattening a module into the root beside globals.
        let ir = ts_gen_abi::text::parse(
            "ir 1;\n\
             interface listen {}\n\
             module \"app\" { listen(p: listen.Port); namespace listen { enum Port { Str(str); F64(f64); } } export { listen }; }",
        )
        .unwrap();
        let (out, _) = crate::generate_from_ir(
            ir,
            Some("app"),
            |_| {},
            &GenerateOptions::new().roots(vec![Root::Ir]),
        )
        .unwrap();
        assert!(out.contains("pub type listen;"), "{out}");
        assert!(out.contains("pub mod listen_2 {"), "{out}");
        assert!(!out.contains("pub mod listen {"), "{out}");

        // Type re-export alias colliding with a namespace beside it.
        let out = rust(
            "ir 1;\n\
             module \"m\" { class _A {} listen(p: listen.Port); namespace listen { enum Port { Str(str); F64(f64); } } export { _A as listen, listen }; }",
            &GenerateOptions::new().roots(vec![Root::Ir]),
        );
        assert!(out.contains("pub type listen = _A;"), "{out}");
        assert!(out.contains("pub mod listen_2 {"), "{out}");
        assert!(!out.contains("pub mod listen {"), "{out}");

        // Keyword-suffixed module (`Super` → `super_`) colliding with `super_` and `interface super_`.
        let out = rust(
            "ir 1;\n\
             interface super_ { get a(): super_.A; }\n\
             Super(a: Super.A);\n\
             namespace super_ { enum A { Str(str); F64(f64); } }\n\
             namespace Super { enum A { Str(str); Bool(bool); } }",
            &GenerateOptions::new().roots(vec![Root::Ir]),
        );
        assert!(out.contains("pub type super_;"), "{out}");
        assert!(!out.contains("pub mod super_ {"), "{out}");
        assert!(
            out.contains("pub enum A {") && out.contains("pub enum A2 {"),
            "{out}"
        );
    }
    #[test]
    fn a_type_and_a_namespace_of_one_name_are_exported_apart() {
        let out = rust(
            "ir 1;\nmodule \"m\" { class _F {} namespace _F { g(); } export { _F as F }; }",
            &GenerateOptions::new().roots(vec![Root::Ir]),
        );
        for item in [
            "js_name = \"F\")]\n        #[derive(Debug, Clone, PartialEq, Eq)]\n        pub type _F;",
            "pub type F = _F;",
            "pub mod f {",
            "#[wasm_bindgen(js_namespace = \"F\")]\n            pub fn g();",
        ] {
            assert!(out.contains(item), "no `{item}` in:\n{out}");
        }
        assert!(!out.contains("pub mod F"), "{out}");
    }
    #[test]
    fn a_variable_is_a_static_read_only() {
        let ir = ts_gen_abi::text::parse("ir 1;\nget level(): f64;\nset level(value: f64);");
        let options = GenerateOptions::new();
        let (out, diagnostics) =
            crate::generate_from_ir(ir.unwrap(), None, |_| {}, &options).unwrap();
        assert!(
            out.contains("pub static level: f64;") && !out.contains("set_level"),
            "{out}"
        );
        assert!(
            diagnostics.warnings.is_empty(),
            "{:?}",
            diagnostics.warnings
        );
    }
}
