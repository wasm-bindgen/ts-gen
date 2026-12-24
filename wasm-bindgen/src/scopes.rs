//! The names of the Rust output: what a declaration, a value and a member
//! are called where they are emitted, so that JS names converting alike
//! stay apart, and what a module's export list calls its declarations.

use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::rc::Rc;

use proc_macro2::TokenStream;

use ts_gen_abi::ir::{is_builtin_name, Decl, Indexing, JsEntries, Member, MemberKind};
use ts_gen_abi::resolve::Location;

use crate::names::{fn_ident, ident, At};
use crate::naming::{self, naming_priority, rustify, Kind, LocalScope, Suffix};
use crate::overloads::js_name;
use crate::Gen;

/// What a name of a scope is declared for.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Key {
    /// A type's property or method of a JS name.
    Member {
        is_static: bool,
        property: bool,
        /// Element access, which is named apart from a method of its name.
        index: Option<Indexing>,
        js: String,
    },
    /// A function, variable or constant: its module, JS namespace and JS
    /// name, and which it is.
    Value(Option<String>, Vec<String>, String, Value),
}

impl Key {
    /// The key of the member `m` of a type: none for a constructor or a
    /// constant.
    pub(crate) fn member(m: &Member) -> Option<Key> {
        let property = match m.kind {
            MemberKind::Get(_) | MemberKind::Set(_) => true,
            MemberKind::Method(_) => false,
            MemberKind::New(_) | MemberKind::Const(..) => return None,
        };
        Some(Key::Member {
            is_static: m.is_static,
            property,
            index: m.indexing(),
            js: js_name(m).to_string(),
        })
    }

    fn js(&self) -> &str {
        match self {
            Key::Member { js, .. } | Key::Value(_, _, js, _) => js,
        }
    }
}

/// A function's or accessor's name as it is spelled: a keyword takes a
/// trailing underscore.
pub(crate) fn public(name: &str) -> String {
    fn_ident(name).to_string()
}

/// The name a setter's `set_` stands before: `base` without the
/// underscore a keyword takes.
fn stem(base: &str) -> &str {
    match base.strip_suffix('_') {
        Some(bare) if public(bare) == base => bare,
        _ => base,
    }
}

/// What a module declares a value as.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Value {
    Fn,
    Variable,
    Const,
}

impl Value {
    pub(crate) fn of(m: &Member) -> Value {
        match m.kind {
            MemberKind::Get(_) | MemberKind::Set(_) => Value::Variable,
            MemberKind::Const(..) => Value::Const,
            MemberKind::Method(_) | MemberKind::New(_) => Value::Fn,
        }
    }

    /// What its name is cased as.
    pub(crate) fn kind(self) -> Kind {
        match self {
            Value::Const => Kind::Const,
            Value::Fn | Value::Variable => Kind::Value,
        }
    }
}

/// Names the function, variable or constant `m` of `at`, which the Rust
/// module `module` declares and JS has in `namespace`.
fn value(
    gen: &Gen<'_>,
    m: &Member,
    at: &At<'_>,
    module: &[String],
    namespace: &[String],
    values: &mut Vec<Pending>,
) {
    let set = matches!(m.kind, MemberKind::Set(_));
    let value = Value::of(m);
    for form in gen.forms(m, at) {
        let name = naming::ident_chars(&form.rust);
        let candidate = match value {
            Value::Const => ident(&name).to_string(),
            Value::Fn | Value::Variable => public(&name),
        };
        let module_js = at.module.map(Into::into);
        let key = Key::Value(module_js, namespace.to_vec(), form.js, value);
        values.push((module.to_vec(), key, candidate, set));
    }
}

/// Declares in `taken` each constant of `constants`, a JS name with the
/// Rust name it would have, and returns the names in their order. One
/// whose JS name is its Rust name claims it first, as a function's does
/// ([`naming_priority`]), and the rest are numbered as they are declared.
fn declare_constants(taken: &mut LocalScope, constants: &[(&str, String)]) -> Vec<String> {
    let mut order: Vec<usize> = (0..constants.len()).collect();
    order.sort_by_key(|i| naming_priority(constants[*i].0, &constants[*i].1));
    let mut names = vec![String::new(); constants.len()];
    for i in order {
        names[i] = taken.declare(&constants[i].1, Suffix::Snake);
    }
    names
}

/// The names of one Rust scope: a type's extern block and constants, or
/// a module's functions, variables and constants. The declared names are
/// chosen up front and held until their bindings are emitted, so a
/// derived name (`load_promise`, `set_data`) yields to a declared one and is
/// numbered.
#[derive(Default)]
pub(crate) struct Scope {
    taken: RefCell<LocalScope>,
    bases: HashMap<Key, String>,
    setters: HashMap<Key, String>,
    /// The constants of a module still to be emitted, which a function
    /// of the JS name is apart from.
    constants: RefCell<HashMap<Key, String>>,
    /// The base a property named like a generated name had before it took
    /// its trailing underscore, which its setter follows.
    stems: HashMap<Key, String>,
    emitted: RefCell<HashSet<(Key, bool)>>,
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
    /// and a static named like an instance member `_static`. Element
    /// access named like a member, or like the `set_` name of a property,
    /// takes `_index`: a member of the type's own or one of `reached`,
    /// which its deref reaches.
    pub(crate) fn of_members<'m>(
        members: impl Iterator<Item = &'m Member> + Clone,
        reached: impl Iterator<Item = &'m Member>,
        generated: &[&str],
    ) -> Scope {
        let mut scope = Scope::default();
        let taken = scope.taken.get_mut();
        generated.iter().for_each(|name| {
            taken.claim(*name);
        });
        let mut keys: Vec<Key> = members.clone().filter_map(Key::member).collect();
        let order = |key: &Key| match key {
            Key::Member {
                is_static,
                index,
                js,
                ..
            } => {
                let priority = naming_priority(js, &naming::snake_ident(js));
                (*is_static, index.is_some(), priority)
            }
            Key::Value(..) => (false, false, 0),
        };
        keys.sort_by_key(order);
        let mut instance = HashSet::new();
        // A property's `set_` name is its setter's, or the private one
        // its factory writes it through.
        let name = |named: &mut HashSet<(bool, String)>, key: &Key| {
            let Key::Member {
                is_static,
                property,
                index: None,
                js,
            } = key
            else {
                return;
            };
            let snake = naming::snake_ident(js);
            if *property {
                named.insert((*is_static, format!("set_{snake}")));
            }
            named.insert((*is_static, snake));
        };
        let mut named = HashSet::new();
        for key in reached.filter_map(Key::member) {
            name(&mut named, &key);
        }
        for key in keys {
            let Key::Member {
                is_static,
                property,
                index,
                js,
            } = &key
            else {
                continue;
            };
            if scope.bases.contains_key(&key) {
                continue;
            }
            let mut snake = naming::snake_ident(js);
            match index {
                Some(_) if named.contains(&(*is_static, snake.clone())) => snake.push_str("_index"),
                Some(_) => {}
                None => name(&mut named, &key),
            }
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

    /// Whether `key`'s getter, or its setter for `set`, isn't emitted
    /// yet: a redeclared variable is emitted once.
    pub(crate) fn first(&self, key: &Key, set: bool) -> bool {
        self.emitted.borrow_mut().insert((key.clone(), set))
    }

    /// The name of the constant `key` of a module, the first time it is
    /// asked: a redeclared constant is emitted once.
    pub(crate) fn constant(&self, key: &Key) -> Option<String> {
        self.constants.borrow_mut().remove(key)
    }

    /// The names of `constants`, a type's, in their order: each its name
    /// as a [`Kind::Const`], numbered where a member or another constant
    /// is spelled so. An `impl` holds its functions and its constants as
    /// one set of names.
    pub(crate) fn constants(&self, constants: &[&Member]) -> Vec<String> {
        let js = constants.iter().map(|m| m.kind.name().unwrap_or_default());
        let cased = |js: &str| naming::ident_chars(&rustify(Kind::Const, js));
        let named: Vec<(&str, String)> = js.map(|js| (js, ident(&cased(js)).to_string())).collect();
        declare_constants(&mut self.taken.borrow_mut(), &named)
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

/// A function or variable of a module as one of the names it is bound
/// under.
pub(crate) struct Form {
    /// The name it is named from in Rust, before the scope's numbering.
    pub(crate) rust: String,
    /// The JS name it binds.
    pub(crate) js: String,
}

/// How a type claims a name of its Rust module, in the order they claim.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Claim {
    /// The name it is declared under.
    Declared,
    /// Another name its module exports it under.
    Alias,
    /// The name of one its module doesn't export, which yields to those.
    Local,
}

/// A type name still to be claimed: the Rust module that declares it, the
/// type, and the name it is cased from.
type PendingType = (Vec<String>, Location, String, Claim);

/// The name the IR declares a type under: one past a built-in name
/// (`Str_`) is the name it escapes.
pub(crate) fn declared_name(name: &str) -> &str {
    let escaped = name.strip_suffix('_').filter(|js| is_builtin_name(js));
    escaped.unwrap_or(name)
}

/// The names the pass over the IR chooses before anything is emitted.
#[derive(Default)]
pub(crate) struct Names {
    /// The name each type the output declares is declared under.
    types: HashMap<Location, String>,
    /// The type names each Rust module declares.
    declared: HashMap<Vec<String>, LocalScope>,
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
    /// The names each `module` block's export list gives a declaration,
    /// a block `--external` maps among them, which the surface is
    /// without.
    exported: Rc<HashMap<Location, Vec<String>>>,
    /// The functions, variables and constants of each Rust module.
    values: HashMap<Vec<String>, Scope>,
    /// The constants each Rust module declares, which no parameter in
    /// their scope can be named as.
    constants: HashMap<Vec<String>, Vec<String>>,
    empty: Scope,
}

/// A value still to be named: its Rust module, key, candidate name, and
/// whether it is a variable's setter.
type Pending = (Vec<String>, Key, String, bool);

impl Names {
    /// The names of what `gen` emits of `items`.
    pub(crate) fn build(gen: &Gen<'_>, items: &[Decl]) -> Names {
        let mut names = Names::default();
        let mut exported: HashMap<Location, Vec<String>> = HashMap::new();
        for d in items {
            let Decl::Module(m) = d else { continue };
            for d in &m.items {
                let loc = Location {
                    module: Some(m.spec.clone()),
                    path: d.name().into_iter().map(Into::into).collect(),
                };
                for name in m.exported_as(d) {
                    let listed = exported.entry(loc.clone()).or_default();
                    if !listed.iter().any(|n| n == name) {
                        listed.push(name.into());
                    }
                }
            }
        }
        names.exported = Rc::new(exported);
        let (mut values, mut types) = (Vec::new(), Vec::new());
        names.container(gen, items, &At::default(), &mut values, &mut types);
        names.claim_types(types);
        let mut modules: BTreeMap<Vec<String>, Vec<(Key, String, bool)>> = BTreeMap::new();
        for (module, key, candidate, set) in values {
            let named = modules.entry(module).or_default();
            match named.iter_mut().find(|(k, ..)| *k == key) {
                Some(found) => found.2 |= set,
                None => named.push((key, candidate, set)),
            }
        }
        for (module, named) in modules {
            let constant =
                |(key, ..): &(Key, String, bool)| matches!(key, Key::Value(.., Value::Const));
            let (constants, mut named): (Vec<_>, Vec<_>) = named.into_iter().partition(constant);
            let priority = |(key, candidate, _): &(Key, String, bool)| match key {
                Key::Value(_, _, js, _) => naming_priority(js, candidate.trim_end_matches('_')),
                Key::Member { .. } => 0,
            };
            named.sort_by_key(priority);
            let mut scope = Scope::default();
            let taken = scope.taken.get_mut();
            for (key, candidate, _) in &named {
                let name = taken.declare(candidate, Suffix::Snake);
                scope.bases.insert(key.clone(), name);
            }
            // As a type's do, every setter that can keep `set_<base>` does
            // before any is numbered.
            let written = named.iter().filter(|(.., set)| *set);
            let setters =
                written.map(|(key, ..)| (key, format!("set_{}", stem(&scope.bases[key]))));
            let (kept, numbered): (Vec<_>, Vec<_>) =
                setters.partition(|(_, setter)| taken.claim(setter.clone()));
            let numbered = numbered
                .into_iter()
                .map(|(key, setter)| (key, taken.declare(&setter, Suffix::Snake)));
            let setters: Vec<(Key, String)> = kept
                .into_iter()
                .chain(numbered)
                .map(|(key, setter)| (key.clone(), setter))
                .collect();
            scope.setters.extend(setters);
            let held = scope.bases.values().chain(scope.setters.values());
            let held: Vec<String> = held.cloned().collect();
            held.into_iter().for_each(|name| taken.reserve(name));
            // A module holds its functions, variables and constants as one
            // set of names, which the functions and variables claim first.
            let named: Vec<(&str, String)> = constants
                .iter()
                .map(|(key, candidate, _)| (key.js(), candidate.clone()))
                .collect();
            let declared = declare_constants(taken, &named);
            let held = names.constants.entry(module.clone()).or_default();
            for ((key, ..), name) in constants.iter().zip(declared) {
                held.push(name.clone());
                scope.constants.get_mut().insert(key.clone(), name);
            }
            names.values.insert(module, scope);
        }
        names
    }

    /// Names the declarations of `items`, a container at `at`, and of the
    /// containers inside it.
    fn container<'a>(
        &mut self,
        gen: &Gen<'_>,
        items: &'a [Decl],
        at: &At<'a>,
        values: &mut Vec<Pending>,
        types: &mut Vec<PendingType>,
    ) {
        let ns: Vec<String> = at.ns.iter().map(|s| s.to_string()).collect();
        let module = self.rust_mod(gen, at.module, &ns);
        // Only the top level of a `module` block has an export list.
        if at.module.is_some() && at.ns.is_empty() {
            self.exports(gen, items, at, &module, types);
        } else {
            for d in items {
                let (Decl::Class(_) | Decl::Enum(_) | Decl::Alias(_) | Decl::Struct(_)) = d else {
                    continue;
                };
                let name = d.name().unwrap_or_default();
                let loc = at.loc(name);
                if gen.names(d, &loc) {
                    let name = declared_name(name).to_string();
                    types.push((module.clone(), loc, name, Claim::Declared));
                }
            }
        }
        let namespace = self.js_namespace(gen, at);
        for d in items {
            match d {
                Decl::Namespace(n) => {
                    self.container(gen, &n.items, &at.inside(&n.name), values, types)
                }
                Decl::Module(m) => {
                    let inner = At {
                        module: Some(&m.spec),
                        ns: Vec::new(),
                    };
                    self.container(gen, &m.items, &inner, values, types)
                }
                Decl::Member(m) if !m.export => {
                    if gen
                        .surface
                        .value(&at.loc(m.kind.name().unwrap_or_default()))
                    {
                        value(gen, m, at, &module, &namespace, values);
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

    /// Claims the name of each of `types` in its Rust module: its JS name
    /// in `UpperCamelCase`, numbered where another type of the module
    /// cases to it. The names types are declared under claim first, then
    /// the other names a module exports a type under and last the types
    /// it doesn't export; among those, the one spelled as the Rust name
    /// keeps it, and then the first declared.
    fn claim_types(&mut self, types: Vec<PendingType>) {
        let cased = |(module, loc, name, claim): PendingType| {
            let cased = rustify(Kind::Type, &name);
            (module, loc, naming_priority(&name, &cased), cased, claim)
        };
        let mut types: Vec<_> = types.into_iter().map(cased).collect();
        types.sort_by_key(|(_, _, priority, _, claim)| (*claim, *priority));
        for (module, loc, _, cased, claim) in types {
            let scope = self.declared.entry(module).or_default();
            let own = self.types.get(&loc);
            if claim != Claim::Alias {
                if own.is_none() {
                    let name = scope.declare(&cased, Suffix::Pascal);
                    self.types.insert(loc, name);
                }
                continue;
            }
            let aliases = self.aliases.entry(loc).or_default();
            if own != Some(&cased) && !aliases.contains(&cased) {
                aliases.push(scope.declare(&cased, Suffix::Pascal));
            }
        }
    }

    /// Names the types and namespaces of `items`, the top level of a
    /// `module` block, by its export list. A block's exports and locals
    /// are apart in JS and share one Rust module: the exported take their
    /// names, and a local takes a suffix where its name is taken.
    fn exports(
        &mut self,
        gen: &Gen<'_>,
        items: &[Decl],
        at: &At<'_>,
        module: &[String],
        pending: &mut Vec<PendingType>,
    ) {
        let lists = self.exported.clone();
        let public = |loc: &Location| {
            let mut names = lists.get(loc).cloned().unwrap_or_default();
            names.sort_by_key(|n| n == "default");
            names
        };
        let own_js = |loc: &Location| gen.symbols.js_path(loc.module.as_deref(), &loc.path);
        let own_js = |loc: &Location| own_js(loc).pop().unwrap_or_default();
        let mut mods = LocalScope::default();
        let mut local_mods = Vec::new();
        let mut claim = |loc: &Location, name: &str, claim: Claim| {
            pending.push((module.to_vec(), loc.clone(), name.to_string(), claim));
        };
        for d in items {
            let Some(name) = d.name() else { continue };
            let loc = at.loc(name);
            let exported = public(&loc);
            match d {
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
                        true => rustify(Kind::Value, &own),
                        false => rustify(Kind::Value, first),
                    };
                    mods.claim(name.clone());
                    let others = exported.iter().filter(|n| *n != "default");
                    let aliases = self.mod_aliases.entry(loc.clone()).or_default();
                    for alias in others.map(|n| rustify(Kind::Value, n)) {
                        mods.claim(alias.clone());
                        if alias != name && !aliases.contains(&alias) {
                            aliases.push(alias);
                        }
                    }
                    self.mods.insert(loc, name);
                }
                Decl::Class(_) | Decl::Enum(_) | Decl::Alias(_) | Decl::Struct(_) => {
                    if !gen.names(d, &loc) {
                        continue;
                    }
                    if exported.is_empty() {
                        claim(&loc, declared_name(name), Claim::Local);
                        continue;
                    }
                    // One exported under its JS name is known by that.
                    let js = d.meta().attrs.js.rename();
                    let rust = match js.filter(|js| exported.iter().any(|n| n == js)) {
                        Some(js) => js,
                        None => declared_name(name),
                    };
                    claim(&loc, rust, Claim::Declared);
                    let others = exported.iter().filter(|n| *n != "default" && *n != rust);
                    others.for_each(|other| claim(&loc, other, Claim::Alias));
                    if exported[0] != own_js(&loc) && !exported.iter().any(|n| n == rust) {
                        self.js.insert(loc, exported[0].clone());
                    }
                }
                Decl::Member(_) | Decl::Module(_) => {}
            }
        }
        for loc in local_mods {
            let name = mods.declare(&rustify(Kind::Value, &own_js(&loc)), Suffix::Snake);
            self.mods.insert(loc, name);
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
            out.push(match self.mods.get(&loc) {
                Some(name) => name.clone(),
                None => rustify(Kind::Value, js),
            });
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

    /// The name the type at `loc` is declared under: its JS name in
    /// `UpperCamelCase`, as its Rust module numbers it.
    pub(crate) fn ty(&self, loc: &Location) -> String {
        match self.types.get(loc) {
            Some(name) => name.clone(),
            None => {
                let own = loc.path.last().map_or("", String::as_str);
                rustify(Kind::Type, declared_name(own))
            }
        }
    }

    /// Whether the Rust module `module` declares a type named `name`.
    pub(crate) fn declares(&self, module: &[String], name: &str) -> bool {
        (self.declared.get(module)).is_some_and(|scope| scope.claimed(name))
    }

    /// The other names the module of the type at `loc` exports it under.
    pub(crate) fn aliases(&self, loc: &Location) -> &[String] {
        self.aliases.get(loc).map_or(&[], Vec::as_slice)
    }

    /// The other modules the namespace at `loc` is exported as.
    pub(crate) fn mod_aliases(&self, loc: &Location) -> &[String] {
        self.mod_aliases.get(loc).map_or(&[], Vec::as_slice)
    }

    /// The scope of the functions and variables of the Rust module `module`.
    pub(crate) fn values(&self, module: &[String]) -> &Scope {
        self.values.get(module).unwrap_or(&self.empty)
    }

    /// The identifiers of `params`, a parameter list of the Rust module
    /// `module`: each as [`Naming::param`] spells it, and names converting
    /// alike are numbered.
    pub(crate) fn params<'p>(
        &self,
        module: &[String],
        params: impl Iterator<Item = &'p str>,
    ) -> Vec<syn::Ident> {
        let mut taken = LocalScope::default();
        params
            .map(|p| {
                let name = self.param(module, &rustify(Kind::Value, p));
                ident(&taken.declare(&name, Suffix::Param))
            })
            .collect()
    }

    /// `name` as a parameter of the Rust module `module` is spelled: the
    /// identifier it is written as, which is what a constant is named by
    /// (`1` is `_1`). One named like a constant in scope, which a child
    /// module imports from its parent, takes a trailing underscore, as
    /// does one wasm-bindgen splits into a numbered constant's name
    /// (`a_1` … `a_4`).
    pub(crate) fn param(&self, module: &[String], name: &str) -> String {
        use syn::ext::IdentExt;
        let mut name = ident(name).unraw().to_string();
        let split = (1..=4).map(|n| format!("{name}_{n}"));
        let mut bound = std::iter::once(name.clone()).chain(split);
        if bound.any(|b| self.is_constant(module, &b)) {
            name.push('_');
        }
        name
    }

    /// Whether a constant named `name` is in scope in the Rust module
    /// `module`: its own, or one a parent module declares.
    pub(crate) fn is_constant(&self, module: &[String], name: &str) -> bool {
        let mut outer = (0..=module.len()).filter_map(|n| self.constants.get(&module[..n]));
        outer.any(|constants| constants.iter().any(|c| c == name))
    }
}

impl<'a> Gen<'a> {
    /// Whether the output declares a type for `d`, a class, enum or alias
    /// at `loc`: one its surface holds that stands for no other crate's.
    pub(crate) fn declares(&self, d: &Decl, loc: &Location) -> bool {
        let stub = matches!(d, Decl::Class(c) if self.stands_for_external(c, loc));
        !stub && self.surface.ty(loc).is_some()
    }

    /// Whether the type `d` at `loc` has a name of its Rust module: every
    /// type of the IR, held or not, so that what is exported renames
    /// none. One that stands for another crate's has that crate's name,
    /// unless a mapping of its module or namespace names it by this one.
    fn names(&self, d: &Decl, loc: &Location) -> bool {
        let stub = matches!(d, Decl::Class(c) if self.stands_for_external(c, loc));
        !stub || self.named_by_mapping(loc)
    }

    /// The names the function, variable or constant `m`, declared at
    /// `at`, is bound under: each its module exports it as, else its own.
    /// A default export has no name of its own, so it keeps the local one.
    pub(crate) fn forms(&self, m: &Member, at: &At<'_>) -> Vec<Form> {
        let own = js_name(m);
        let loc = at.loc(m.kind.name().unwrap_or_default());
        let mut exported = self.surface.exported_as(&loc).to_vec();
        exported.sort_by_key(|n| n == "default");
        let kind = Value::of(m).kind();
        let mut forms: Vec<Form> = Vec::new();
        for public in exported {
            let mut rust = rustify(kind, naming::rust_name(own, &public));
            if forms.iter().any(|f| f.rust == rust) {
                rust = rustify(kind, &public);
            }
            forms.push(Form { rust, js: public });
        }
        if forms.is_empty() {
            forms.push(Form {
                rust: rustify(kind, own),
                js: own.to_string(),
            });
        }
        forms
    }
}

#[cfg(test)]
mod tests {
    use ts_gen_abi::ir::Path;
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
            "class C { load(): future<f64>; load_promise(): f64; toString(): str throws; try_to_string(): f64; }",
            &[
                "pub async fn load(this: &C) -> Result<f64, JsValue>;",
                "js_name = \"load\")]\n    pub fn load_promise_2(this: &C) -> Promise<Number>;",
                "#[wasm_bindgen(method)]\n    pub fn load_promise(this: &C) -> f64;",
                "js_name = \"toString\")]\n    pub fn try_to_string_2(this: &C) -> Result<String, JsValue>;",
                "#[wasm_bindgen(method)]\n    pub fn try_to_string(this: &C) -> f64;",
                "f.write_str(&self.try_to_string_2().map_err(|_| core::fmt::Error)?)",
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
    fn a_variable_is_named_as_a_function_is() {
        has(
            "get val(): f64;\nget type(): f64;\nset type(v: f64);",
            &[
                "#[wasm_bindgen(getter)]\n    pub fn val() -> f64;",
                "#[wasm_bindgen(getter, js_name = \"type\")]\n    pub fn type_() -> f64;",
                "#[wasm_bindgen(setter)]\n    pub fn set_type(val: f64);",
            ],
        );
    }

    #[test]
    fn a_variable_and_a_function_of_one_name_are_numbered_as_declared() {
        has(
            "get name(): str;\nset name(v: str);\nname(): f64;",
            &[
                "pub fn name() -> String;",
                "#[wasm_bindgen(setter)]\n    pub fn set_name(val: &str);",
                "#[wasm_bindgen(js_name = \"name\")]\n    pub fn name_2() -> f64;",
            ],
        );
        has(
            "name(): f64;\nget name(): str;",
            &[
                "pub fn name() -> f64;",
                "#[wasm_bindgen(getter, js_name = \"name\")]\n    pub fn name_2() -> String;",
            ],
        );
    }

    #[test]
    fn a_setter_s_name_yields_to_a_declared_one() {
        has(
            "get level(): f64;\nset level(v: f64);\nset_level(): f64;\nget setLevel(): f64;",
            &[
                "pub fn set_level() -> f64;",
                "#[wasm_bindgen(getter, js_name = \"setLevel\")]\n    pub fn set_level_2() -> f64;",
                "#[wasm_bindgen(setter, js_name = \"level\")]\n    pub fn set_level_3(val: f64);",
            ],
        );
    }

    #[test]
    fn a_redeclared_variable_is_emitted_once() {
        let options = GenerateOptions::new();
        let out = rust(
            "ir 1;\nnamespace N { get limit(): f64; set limit(v: f64); }\nnamespace N { get limit(): f64; set limit(v: f64); }",
            &options,
        );
        assert_eq!(out.matches("pub fn limit").count(), 1, "{out}");
        assert_eq!(out.matches("pub fn set_limit").count(), 1, "{out}");
    }

    #[test]
    fn a_parameter_named_like_a_variable_keeps_its_name() {
        has(
            "get limit(): f64;\ntake(limit: f64, a_b: f64, aB: f64);",
            &["pub fn take(limit: f64, a_b: f64, a_b2: f64);"],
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
                "js_name = \"H\")]\n        #[derive(Debug, Clone, PartialEq, Eq)]\n        pub type Q;",
                "#[allow(dead_code)]\n    pub type H = Q;",
                "pub type H2;",
                "#[wasm_bindgen(js_name = \"use\")]\n        pub fn use_(h: &H2, q: &Q);",
            ],
        );
    }
    #[test]
    fn a_type_is_cased_and_bound_by_its_js_name() {
        has(
            "class DOMTokenList { new(); item(i: f64): str; static supports(s: str): bool; }\ninterface WEBGL_draw_buffers { drawBuffersWEBGL(n: f64); }\ntype XMLThing = DOMTokenList;",
            &[
                "# [wasm_bindgen (extends = Object , js_name = \"DOMTokenList\")]\n    #[derive(Debug, Clone, PartialEq, Eq)]\n    pub type DomTokenList;",
                "#[wasm_bindgen(constructor, js_class = \"DOMTokenList\")]\n    pub fn new() -> DomTokenList;",
                "pub fn item(this: &DomTokenList, i: f64) -> String;",
                "# [wasm_bindgen (static_method_of = DomTokenList , js_class = \"DOMTokenList\")]\n    pub fn supports(s: &str) -> bool;",
                // A shape names no JS class.
                "# [wasm_bindgen (extends = Object , is_type_of = JsValue :: is_object)]\n    #[derive(Debug, Clone, PartialEq, Eq)]\n    pub type WebglDrawBuffers;",
                "#[wasm_bindgen(method, js_name = \"drawBuffersWEBGL\")]\n    pub fn draw_buffers_webgl(this: &WebglDrawBuffers, n: f64);",
                "pub type XmlThing = DomTokenList;",
            ],
        );
    }

    #[test]
    fn types_casing_alike_are_numbered_the_exact_name_first() {
        has(
            "class URL { new(); }\nclass Url { new(); }\nclass url {}\ntake(a: URL, b: Url, c: url);",
            &[
                "# [wasm_bindgen (extends = Object)]\n    #[derive(Debug, Clone, PartialEq, Eq)]\n    pub type Url;",
                "#[wasm_bindgen(constructor)]\n    pub fn new() -> Url;",
                "# [wasm_bindgen (extends = Object , js_name = \"URL\")]\n    #[derive(Debug, Clone, PartialEq, Eq)]\n    pub type Url2;",
                "#[wasm_bindgen(constructor, js_class = \"URL\")]\n    pub fn new() -> Url2;",
                "# [wasm_bindgen (extends = Object , js_name = \"url\")]\n    #[derive(Debug, Clone, PartialEq, Eq)]\n    pub type Url3;",
                "pub fn take(a: &Url2, b: &Url, c: &Url3);",
            ],
        );
    }

    #[test]
    fn a_types_name_is_its_modules_whatever_is_exported() {
        let ir = "ir 1;\nclass URL { go(); }\nclass Url { go(); }";
        let named = |roots: &[&str]| {
            let roots = roots.iter().map(|r| Root::Decl(Path::new([*r])));
            rust(ir, &GenerateOptions::new().roots(roots.collect()))
        };
        let url =
            "js_name = \"URL\")]\n    #[derive(Debug, Clone, PartialEq, Eq)]\n    pub type Url2;";
        let exact =
            "(extends = Object)]\n    #[derive(Debug, Clone, PartialEq, Eq)]\n    pub type Url;";
        let one = named(&["URL"]);
        assert!(one.contains(url) && !one.contains("pub type Url;"), "{one}");
        let other = named(&["Url"]);
        assert!(other.contains(exact) && !other.contains("Url2"), "{other}");
        let both = named(&["Url", "URL"]);
        assert!(both.contains(url) && both.contains(exact), "{both}");
    }

    #[test]
    fn a_type_exported_under_a_name_keeps_it_from_one_casing_to_it() {
        let out = rust(
            "ir 1;\nmodule \"m\" { class URL { go(); } class Url { go(); } export { Url, URL as Other }; }",
            &GenerateOptions::new().roots(vec![Root::Ir]),
        );
        for item in [
            "(extends = Object)]\n        #[derive(Debug, Clone, PartialEq, Eq)]\n        pub type Url;",
            "js_name = \"Other\")]\n        #[derive(Debug, Clone, PartialEq, Eq)]\n        pub type Url2;",
        ] {
            assert!(out.contains(item), "no `{item}` in:\n{out}");
        }
    }

    #[test]
    fn a_name_made_from_a_types_is_made_from_its_rust_name() {
        has(
            "interface DOMPointInit { @js(object) new(); get x(): f64?; set x(v: f64); }\ninterface DomPointInitBuilder { get y(): f64; }\ninterface HTMLOpts { @js(object) new(); get x(): f64?; set x(v: f64); }\nclass URL {}\nenum Either { URL(URL); List(arr<URL>); Opts(HTMLOpts); }\npick(e: Either);",
            &[
                // A type declared beside the builder under its name
                // keeps it.
                "pub fn builder() -> DomPointInitBuilder_ {",
                "pub type DomPointInitBuilder;",
                "pub struct HtmlOptsBuilder {",
                "pub enum Either {\n    Url(Url),\n    VecOfUrl(Vec<Url>),\n    HtmlOpts(HtmlOpts),\n}",
            ],
        );
    }

    #[test]
    fn types_two_containers_declare_in_one_rust_module_are_numbered() {
        let options = GenerateOptions::new().roots(vec![Root::Ir]);
        let ir = ts_gen_abi::text::parse(
            "ir 1;\nclass Conn { go(); }\nmodule \"m\" { class Conn { stop(); } export { Conn }; }",
        );
        let (out, _) = crate::generate_from_ir(ir.unwrap(), Some("m"), |_| {}, &options).unwrap();
        for item in ["pub type Conn;", "pub type Conn2;"] {
            assert!(out.contains(item), "no `{item}` in:\n{out}");
        }
    }

    #[test]
    fn a_constructor_standing_outside_the_type_leaves_new_free() {
        has(
            "class S { @js(name = \"new\") static new_(): S; @js(new = SN) new(); }",
            &["(static_method_of = S)]\n    pub fn new() -> S;"],
        );
    }
    #[test]
    fn a_type_and_a_namespace_of_one_name_are_exported_apart() {
        let out = rust(
            "ir 1;\nmodule \"m\" { class _F {} namespace _F { g(); } export { _F as F }; }",
            &GenerateOptions::new().roots(vec![Root::Ir]),
        );
        for item in [
            "# [wasm_bindgen (extends = Object)]\n        #[derive(Debug, Clone, PartialEq, Eq)]\n        pub type F;",
            "pub mod f {",
            "#[wasm_bindgen(js_namespace = \"F\")]\n            pub fn g();",
        ] {
            assert!(out.contains(item), "no `{item}` in:\n{out}");
        }
        assert!(
            !out.contains("pub mod F") && !out.contains("pub type F ="),
            "{out}"
        );
    }
    #[test]
    fn a_constant_is_named_in_upper_case_and_one_spelled_so_first() {
        let consts = "const maxValue: u8 = 1; const MAX_VALUE: u8 = 2; const max_value: u8 = 3; \
                      const \"2D\": u8 = 4; const TEXTURE_2D: u8 = 5; const \"text/plain\": u8 = 6; \
                      const innerHTML: u8 = 7; const texImage2D: u8 = 8;";
        let names = [
            "pub const MAX_VALUE_2: u8 = 1;",
            "pub const MAX_VALUE: u8 = 2;",
            "pub const MAX_VALUE_3: u8 = 3;",
            "pub const _2D: u8 = 4;",
            "pub const TEXTURE_2D: u8 = 5;",
            "pub const TEXT_PLAIN: u8 = 6;",
            "pub const INNER_HTML: u8 = 7;",
            "pub const TEX_IMAGE_2D: u8 = 8;",
        ];
        has(consts, &names);
        has(&format!("namespace N {{ {consts} }}"), &names);
        has(
            &format!("class C {{ {} }}", consts.replace("const", "static const")),
            &[&format!("impl C {{\n    {}\n}}", names.join("\n    "))],
        );
    }

    #[test]
    fn a_constant_is_apart_from_the_function_of_its_name() {
        has(
            "f(): f64;\nconst f: u8 = 1;\nclass C { static f(): f64; f(): f64; static const f: u8 = 2; }",
            &[
                "pub fn f() -> f64;",
                "pub const F: u8 = 1;",
                "pub fn f(this: &C) -> f64;",
                "pub fn f_static() -> f64;",
                "pub const F: u8 = 2;",
            ],
        );
    }

    #[test]
    fn a_constant_is_apart_from_a_variable_s_functions() {
        has(
            "get maxValue(): f64;\nset maxValue(v: f64);\nconst MAX_VALUE: u8 = 1;\n\
             const \"$値\": u8 = 2;\nget \"値\"(): f64;\nset \"値\"(v: f64);",
            &[
                "pub fn max_value() -> f64;",
                "pub fn set_max_value(val: f64);",
                "pub const MAX_VALUE: u8 = 1;",
                "pub fn 値() -> f64;",
                "pub fn set_値(val: f64);",
                "pub const 値_2: u8 = 2;",
            ],
        );
    }

    #[test]
    fn a_constant_spelled_as_a_binding_of_its_scope_is_numbered() {
        has(
            "\"値\"();\nconst \"値\": u8 = 1;\nclass C { static \"値\"(): future<f64>; static const \"値\": u8 = 2; static const _promise: u8 = 3; }",
            &[
                "pub fn 値();",
                "pub const 値_2: u8 = 1;",
                "pub async fn 値() -> Result<f64, JsValue>;",
                "pub fn 値_promise() -> Promise<Number>;",
                "pub const 値_2: u8 = 2;",
                "pub const PROMISE: u8 = 3;",
            ],
        );
    }

    #[test]
    fn a_parameter_spelled_as_a_constant_in_scope_is_respelled() {
        has(
            "const \"値\": u8 = 1;\nnamespace ns { take(\"値\": f64, value: f64); }",
            &[
                "pub const 値: u8 = 1;",
                "pub fn take(値_: f64, value: f64);",
            ],
        );
    }

    #[test]
    fn a_parameter_split_into_a_constant_in_scope_is_respelled() {
        has(
            "\"値\"();\nconst \"値\": u8 = 1;\ntake(\"値\": f64, other: f64);",
            &[
                "pub const 値_2: u8 = 1;",
                "pub fn take(値_: f64, other: f64);",
            ],
        );
    }

    #[test]
    fn a_constant_named_new_leaves_new_to_a_constructor() {
        has(
            "class S { @js(new = SN) new(); static const new: u8 = 1; }",
            &[
                "js_class = \"SN\")]\n    pub fn new() -> S;",
                "impl S {\n    pub const NEW: u8 = 1;\n}",
            ],
        );
    }

    #[test]
    fn constants_of_one_rust_module_are_numbered() {
        let out = rust(
            "ir 1;\nconst LEVEL: u8 = 1;\nmodule \"m\" { const LEVEL: u8 = 2; export { LEVEL }; }\n\
             enum E { @js(\"a\") A; static const LEVEL: u8 = 3; }\nnamespace E { const level: u8 = 4; }",
            &GenerateOptions::new().roots(vec![Root::Ir]),
        );
        let out = out.split_whitespace().collect::<Vec<_>>().join(" ");
        for item in [
            "pub const LEVEL: u8 = 1;",
            "pub mod m { #[allow(unused_imports)] use super::*; pub const LEVEL: u8 = 2; }",
            "pub mod e { #[allow(unused_imports)] use super::*; pub const LEVEL_2: u8 = 4; pub const LEVEL: u8 = 3; }",
        ] {
            assert!(out.contains(item), "no `{item}` in:\n{out}");
        }
        let lib = ts_gen_abi::text::parse(
            "ir 1;\nconst LEVEL: u8 = 1;\nmodule \"m\" { const LEVEL: u8 = 2; export { LEVEL }; }",
        );
        let options = GenerateOptions::new().roots(vec![Root::Global, Root::Module("m".into())]);
        let (out, _) = crate::generate_from_ir(lib.unwrap(), Some("m"), |_| {}, &options).unwrap();
        assert!(
            out.contains("pub const LEVEL: u8 = 1;") && out.contains("pub const LEVEL_2: u8 = 2;"),
            "{out}"
        );
    }

    #[test]
    fn a_variable_is_read_and_written_by_functions() {
        let ir = ts_gen_abi::text::parse("ir 1;\nget level(): f64;\nset level(value: f64);");
        let options = GenerateOptions::new();
        let (out, diagnostics) =
            crate::generate_from_ir(ir.unwrap(), None, |_| {}, &options).unwrap();
        assert!(
            out.contains("pub fn level() -> f64;") && out.contains("pub fn set_level(val: f64);"),
            "{out}"
        );
        assert!(
            diagnostics.warnings.is_empty(),
            "{:?}",
            diagnostics.warnings
        );
    }
}
