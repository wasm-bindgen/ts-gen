//! Features and deprecation, from what each item of the output names.
//!
//! An emitter states only what a declaration states of itself: the
//! features of a callable on its bindings, as `#[__feature(..)]`, a
//! type's by where Rust declares it, and a `#[deprecated]`. [`apply`]
//! then reads the output as `rustc` resolves it. An item that names
//! another needs what that one needs, so it is gated on its features and
//! allows its deprecation, whichever emitter made either.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use proc_macro2::{Delimiter, TokenStream, TokenTree};
use quote::{quote, ToTokens};
use syn::{Attribute, ForeignItem, ImplItem, Item};

/// The attribute an emitter states a binding's features with, outermost
/// first. None is left in the output.
pub(crate) const FEATURE: &str = "__feature";

type Features = BTreeSet<String>;

/// What the IR states that no item of the output carries.
#[derive(Default)]
pub(crate) struct Stated {
    /// The features of each type, outermost first, by the module that
    /// declares it and its name there.
    pub types: HashMap<(Vec<String>, String), Vec<String>>,
}

/// `#[__feature("a", "b")]`, or nothing for no feature.
pub(crate) fn feature_attr(features: &[String]) -> TokenStream {
    if features.is_empty() {
        return quote! {};
    }
    let name = quote::format_ident!("{FEATURE}");
    quote! { #[#name(#(#features),*)] }
}

/// A path as the output writes it, and what follows it.
#[derive(Clone, Debug)]
struct Named {
    segments: Vec<String>,
    /// It is called: `path(..)`.
    call: bool,
}

/// What an item's tokens name.
#[derive(Default)]
struct Scan {
    paths: Vec<Named>,
    /// `.name(..)`.
    methods: Vec<String>,
    /// `#[wasm_bindgen(extends = ..)]`.
    extends: Vec<Vec<String>>,
    /// `#[wasm_bindgen(static_method_of = ..)]`.
    static_of: Option<Vec<String>>,
    /// The bare entries of `#[wasm_bindgen(..)]`.
    flags: Vec<String>,
}

/// The words that are no name.
const KEYWORDS: &[&str] = &[
    "as", "async", "await", "break", "const", "continue", "dyn", "else", "enum", "extern", "false",
    "fn", "for", "if", "impl", "in", "let", "loop", "match", "mod", "move", "mut", "pub", "ref",
    "return", "static", "struct", "trait", "true", "type", "unsafe", "use", "where", "while",
];

/// The words before a name it declares, which names nothing.
const DECLARES: &[&str] = &[
    "fn", "let", "struct", "enum", "type", "mod", "trait", "union",
];

impl Scan {
    fn of(tokens: TokenStream) -> Scan {
        let mut scan = Scan::default();
        scan.tokens(tokens);
        scan
    }

    fn tokens(&mut self, tokens: TokenStream) {
        let tokens: Vec<TokenTree> = tokens.into_iter().collect();
        let punct = |i: usize, c: char| matches!(tokens.get(i), Some(TokenTree::Punct(p)) if p.as_char() == c);
        let colons = |i: usize| punct(i, ':') && punct(i + 1, ':');
        let ident = |i: usize| match tokens.get(i) {
            Some(TokenTree::Ident(id)) => Some(id.to_string()),
            _ => None,
        };
        let mut i = 0;
        while i < tokens.len() {
            match &tokens[i] {
                TokenTree::Punct(p) if p.as_char() == '#' => {
                    let inner = usize::from(punct(i + 1, '!'));
                    if let Some(TokenTree::Group(g)) = tokens.get(i + 1 + inner) {
                        if g.delimiter() == Delimiter::Bracket {
                            self.attribute(g.stream());
                            i += 2 + inner;
                            continue;
                        }
                    }
                    i += 1;
                }
                // A lifetime.
                TokenTree::Punct(p) if p.as_char() == '\'' => i += 2,
                // `::path`: another crate's.
                TokenTree::Punct(_) if colons(i) && ident(i + 2).is_some() => {
                    i += 2;
                    while ident(i).is_some() {
                        i += 1;
                        if colons(i) && ident(i + 2).is_some() {
                            i += 2;
                        }
                    }
                }
                TokenTree::Ident(_) => {
                    let start = i;
                    let mut segments = vec![ident(i).unwrap()];
                    i += 1;
                    while colons(i) && ident(i + 2).is_some() {
                        segments.push(ident(i + 2).unwrap());
                        i += 3;
                    }
                    let call = matches!(tokens.get(i), Some(TokenTree::Group(g)) if g.delimiter() == Delimiter::Parenthesis);
                    let before = start.checked_sub(1).and_then(|b| tokens.get(b));
                    let after_dot =
                        matches!(before, Some(TokenTree::Punct(p)) if p.as_char() == '.');
                    let declared = matches!(before, Some(TokenTree::Ident(w)) if DECLARES.contains(&w.to_string().as_str()));
                    // `name: T` binds a name, as `name!` runs a macro.
                    let binds = punct(i, ':') && (!punct(i + 1, ':') || punct(i + 2, ':'));
                    let word = KEYWORDS.contains(&segments[0].as_str());
                    let bound = segments.len() == 1 && (punct(i, '!') || binds || word);
                    if after_dot {
                        if call || colons(i) {
                            self.methods.push(segments.swap_remove(0));
                        }
                    } else if !declared && !bound {
                        self.paths.push(Named { segments, call });
                    }
                }
                TokenTree::Group(g) => {
                    self.tokens(g.stream());
                    i += 1;
                }
                _ => i += 1,
            }
        }
    }

    /// The inside of a `#[..]`: only `wasm_bindgen`'s names a Rust item,
    /// in the value of an entry.
    fn attribute(&mut self, tokens: TokenStream) {
        let mut tokens = tokens.into_iter();
        let named = matches!(tokens.next(), Some(TokenTree::Ident(id)) if id == "wasm_bindgen");
        let Some(TokenTree::Group(args)) = tokens.next().filter(|_| named) else {
            return;
        };
        let mut entry: Vec<TokenTree> = Vec::new();
        let mut entries = Vec::new();
        for t in args.stream() {
            match &t {
                TokenTree::Punct(p) if p.as_char() == ',' => {
                    entries.push(std::mem::take(&mut entry))
                }
                _ => entry.push(t),
            }
        }
        entries.push(entry);
        for entry in entries {
            let Some(TokenTree::Ident(key)) = entry.first() else {
                continue;
            };
            let key = key.to_string();
            if entry.len() == 1 {
                self.flags.push(key);
                continue;
            }
            let value: TokenStream = entry.into_iter().skip(2).collect();
            let from = self.paths.len();
            self.tokens(value);
            let first = self.paths.get(from).map(|p| p.segments.clone());
            match key.as_str() {
                "extends" => self.extends.extend(first),
                "static_method_of" => self.static_of = first,
                _ => {}
            }
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Kind {
    Mod,
    Block,
    Impl,
    Leaf,
}

/// What a callable is declared on.
enum Owner {
    Free,
    /// The `impl` it stands in.
    Container,
    Type(Vec<String>),
    /// The first type of these the output declares.
    Among(Vec<Named>),
}

struct Node {
    kind: Kind,
    module: usize,
    /// The module, the block or the `impl` it stands in.
    parent: Option<usize>,
    seed: Vec<String>,
    deprecated: bool,
    /// An item of an `extern` block, which the macro expands.
    foreign: bool,
    /// It is public and has a doc of its own.
    documented: bool,
    /// An `impl` of a trait, which has every item of it or isn't one.
    whole: bool,
    /// A struct, whose fields a method is called on.
    fields: bool,
    generics: HashSet<String>,
    scan: Scan,
    /// The type an `impl` is of.
    self_ty: Vec<Named>,
    /// The module it re-exports whole.
    glob: Option<Vec<String>>,
    value: Option<(Owner, String)>,
    /// The variants of an enum that are deprecated.
    variants: Vec<String>,
    refs: Vec<usize>,
    parents: Vec<usize>,
    /// Whether it names something deprecated.
    allows: bool,
    /// A module that states a deprecation the output can't keep.
    undeprecated: bool,
    gate: Features,
}

#[derive(Default)]
struct Module {
    parent: Option<usize>,
    node: Option<usize>,
    children: HashMap<String, usize>,
    types: HashMap<String, usize>,
    functions: HashMap<String, Vec<usize>>,
}

enum Slot<'a> {
    Item(&'a mut Item),
    Foreign(&'a mut ForeignItem),
    Impl(&'a mut ImplItem),
    /// The end of a module, a block or an `impl`.
    Leave,
}

/// Each item of `items`, an `impl`'s and a block's after it, in order.
fn walk(items: &mut [Item], visit: &mut impl FnMut(Slot<'_>)) {
    for item in items {
        // An import brings in what another item declares.
        if matches!(item, Item::Use(u) if !matches!(u.vis, syn::Visibility::Public(_))) {
            continue;
        }
        visit(Slot::Item(item));
        match item {
            Item::Mod(m) => {
                if let Some((_, items)) = &mut m.content {
                    walk(items, visit);
                }
                visit(Slot::Leave);
            }
            Item::ForeignMod(block) => {
                block.items.iter_mut().for_each(|i| visit(Slot::Foreign(i)));
                visit(Slot::Leave);
            }
            Item::Impl(i) => {
                i.items.iter_mut().for_each(|i| visit(Slot::Impl(i)));
                visit(Slot::Leave);
            }
            _ => {}
        }
    }
}

fn item_attrs(item: &mut Item) -> Option<&mut Vec<Attribute>> {
    Some(match item {
        Item::Const(i) => &mut i.attrs,
        Item::Enum(i) => &mut i.attrs,
        Item::ExternCrate(i) => &mut i.attrs,
        Item::Fn(i) => &mut i.attrs,
        Item::ForeignMod(i) => &mut i.attrs,
        Item::Impl(i) => &mut i.attrs,
        Item::Macro(i) => &mut i.attrs,
        Item::Mod(i) => &mut i.attrs,
        Item::Static(i) => &mut i.attrs,
        Item::Struct(i) => &mut i.attrs,
        Item::Trait(i) => &mut i.attrs,
        Item::TraitAlias(i) => &mut i.attrs,
        Item::Type(i) => &mut i.attrs,
        Item::Union(i) => &mut i.attrs,
        Item::Use(i) => &mut i.attrs,
        _ => return None,
    })
}

fn slot_attrs<'s>(slot: &'s mut Slot<'_>) -> Option<&'s mut Vec<Attribute>> {
    match slot {
        Slot::Item(item) => item_attrs(item),
        Slot::Foreign(item) => Some(match item {
            ForeignItem::Fn(i) => &mut i.attrs,
            ForeignItem::Static(i) => &mut i.attrs,
            ForeignItem::Type(i) => &mut i.attrs,
            ForeignItem::Macro(i) => &mut i.attrs,
            _ => return None,
        }),
        Slot::Impl(item) => Some(match item {
            ImplItem::Const(i) => &mut i.attrs,
            ImplItem::Fn(i) => &mut i.attrs,
            ImplItem::Type(i) => &mut i.attrs,
            ImplItem::Macro(i) => &mut i.attrs,
            _ => return None,
        }),
        Slot::Leave => None,
    }
}

fn is_pub(vis: &syn::Visibility) -> bool {
    matches!(vis, syn::Visibility::Public(_))
}

fn type_params(generics: &syn::Generics) -> impl Iterator<Item = String> + '_ {
    generics.type_params().map(|p| p.ident.to_string())
}

/// The leaves of a `use`, each with the name it brings in: none for a
/// glob.
fn uses(tree: &syn::UseTree, path: &mut Vec<String>, out: &mut Vec<(Vec<String>, Option<String>)>) {
    match tree {
        syn::UseTree::Path(p) => {
            path.push(p.ident.to_string());
            uses(&p.tree, path, out);
            path.pop();
        }
        syn::UseTree::Name(n) => {
            let name = n.ident.to_string();
            let full = path.iter().cloned().chain([name.clone()]).collect();
            out.push((full, Some(name)));
        }
        syn::UseTree::Rename(r) => {
            let full = path.iter().cloned().chain([r.ident.to_string()]).collect();
            out.push((full, Some(r.rename.to_string())));
        }
        syn::UseTree::Glob(_) => out.push((path.clone(), None)),
        syn::UseTree::Group(g) => g.items.iter().for_each(|t| uses(t, path, out)),
    }
}

struct Graph {
    nodes: Vec<Node>,
    modules: Vec<Module>,
}

impl Graph {
    /// The items of `file`, with the features and the deprecation each
    /// states, which leave it.
    fn collect(file: &mut syn::File, stated: &Stated) -> Graph {
        let mut graph = Graph {
            nodes: Vec::new(),
            modules: vec![Module::default()],
        };
        let mut path: Vec<String> = Vec::new();
        // The module and the container each item stands in.
        let mut inside: Vec<(usize, Option<usize>, bool)> = vec![(0, None, false)];
        walk(&mut file.items, &mut |mut slot| {
            if matches!(slot, Slot::Leave) {
                let (_, _, module) = inside.pop().unwrap();
                if module {
                    path.pop();
                }
                return;
            }
            let (module, parent, _) = *inside.last().unwrap();
            let id = graph.nodes.len();
            let mut seed = Vec::new();
            let mut deprecated = false;
            if let Some(attrs) = slot_attrs(&mut slot) {
                attrs.retain(|a| {
                    if !a.path().is_ident(FEATURE) {
                        deprecated |= a.path().is_ident("deprecated");
                        return true;
                    }
                    let names = a.parse_args_with(
                        syn::punctuated::Punctuated::<syn::LitStr, syn::Token![,]>::parse_terminated,
                    );
                    seed.extend(names.into_iter().flatten().map(|n| n.value()));
                    false
                });
            }
            let mut node = Node {
                kind: Kind::Leaf,
                module,
                parent,
                seed,
                deprecated,
                foreign: matches!(slot, Slot::Foreign(_)),
                documented: false,
                whole: false,
                fields: matches!(slot, Slot::Item(Item::Struct(_))),
                generics: HashSet::new(),
                scan: Scan::default(),
                self_ty: Vec::new(),
                glob: None,
                value: None,
                variants: Vec::new(),
                refs: Vec::new(),
                parents: Vec::new(),
                allows: false,
                undeprecated: false,
                gate: Features::new(),
            };
            let mut declares: Vec<String> = Vec::new();
            match &slot {
                Slot::Item(Item::Mod(m)) => {
                    node.kind = Kind::Mod;
                    let name = m.ident.to_string();
                    let child = graph.modules.len();
                    graph.modules.push(Module {
                        parent: Some(module),
                        node: Some(id),
                        ..Module::default()
                    });
                    graph.modules[module].children.insert(name.clone(), child);
                    path.push(name);
                    inside.push((child, Some(id), true));
                }
                Slot::Item(Item::ForeignMod(_)) => {
                    node.kind = Kind::Block;
                    inside.push((module, Some(id), false));
                }
                Slot::Item(Item::Impl(i)) => {
                    node.kind = Kind::Impl;
                    node.whole = i.trait_.is_some();
                    node.generics.extend(type_params(&i.generics));
                    node.self_ty = Scan::of(i.self_ty.to_token_stream()).paths;
                    let of = i.trait_.as_ref().map(|(_, path, _)| path.to_token_stream());
                    let header = [i.generics.to_token_stream(), i.self_ty.to_token_stream()];
                    node.scan = Scan::of(header.into_iter().chain(of).collect());
                    inside.push((module, Some(id), false));
                }
                Slot::Item(Item::Use(u)) => {
                    let mut leaves = Vec::new();
                    uses(&u.tree, &mut Vec::new(), &mut leaves);
                    for (path, name) in leaves {
                        match name {
                            Some(name) => {
                                declares.push(name);
                                node.scan.paths.push(Named {
                                    segments: path,
                                    call: false,
                                });
                            }
                            None => node.glob = Some(path),
                        }
                    }
                }
                Slot::Item(item) => {
                    let (name, generics, vis) = match item {
                        Item::Struct(i) => (Some(&i.ident), Some(&i.generics), Some(&i.vis)),
                        Item::Enum(i) => (Some(&i.ident), Some(&i.generics), Some(&i.vis)),
                        Item::Union(i) => (Some(&i.ident), Some(&i.generics), Some(&i.vis)),
                        Item::Trait(i) => (Some(&i.ident), Some(&i.generics), Some(&i.vis)),
                        Item::Type(i) => (Some(&i.ident), Some(&i.generics), Some(&i.vis)),
                        Item::Fn(i) => (None, Some(&i.sig.generics), Some(&i.vis)),
                        Item::Const(i) => (None, None, Some(&i.vis)),
                        Item::Static(i) => (None, None, Some(&i.vis)),
                        _ => (None, None, None),
                    };
                    declares.extend(name.map(|n| n.to_string()));
                    node.generics
                        .extend(generics.into_iter().flat_map(type_params));
                    node.documented = vis.is_some_and(is_pub);
                    if let Item::Fn(f) = item {
                        node.value = Some((Owner::Free, f.sig.ident.to_string()));
                    }
                    if let Item::Enum(e) = item {
                        let deprecated = |v: &&syn::Variant| {
                            v.attrs.iter().any(|a| a.path().is_ident("deprecated"))
                        };
                        node.variants = (e.variants.iter().filter(deprecated))
                            .map(|v| v.ident.to_string())
                            .collect();
                    }
                    node.scan = Scan::of(item.to_token_stream());
                }
                Slot::Foreign(item) => {
                    node.scan = Scan::of(item.to_token_stream());
                    match item {
                        ForeignItem::Type(t) => {
                            declares.push(t.ident.to_string());
                            node.generics.extend(type_params(&t.generics));
                            node.documented = is_pub(&t.vis);
                        }
                        ForeignItem::Fn(f) => {
                            node.generics.extend(type_params(&f.sig.generics));
                            node.documented = is_pub(&f.vis);
                            let has = |flag: &str| node.scan.flags.iter().any(|f| f == flag);
                            let this = f.sig.inputs.first().map(|arg| arg.to_token_stream());
                            let owner = match (&node.scan.static_of, this) {
                                (Some(of), _) => Owner::Type(of.clone()),
                                (None, Some(this)) if has("method") => {
                                    Owner::Among(Scan::of(this).paths)
                                }
                                _ if has("constructor") => {
                                    Owner::Among(Scan::of(f.sig.output.to_token_stream()).paths)
                                }
                                _ => Owner::Free,
                            };
                            node.value = Some((owner, f.sig.ident.to_string()));
                        }
                        ForeignItem::Static(s) => node.documented = is_pub(&s.vis),
                        _ => {}
                    }
                }
                Slot::Impl(item) => {
                    node.scan = Scan::of(item.to_token_stream());
                    let (name, vis) = match item {
                        ImplItem::Fn(f) => {
                            node.generics.extend(type_params(&f.sig.generics));
                            (Some(&f.sig.ident), Some(&f.vis))
                        }
                        ImplItem::Const(c) => (Some(&c.ident), Some(&c.vis)),
                        _ => (None, None),
                    };
                    node.documented = vis.is_some_and(is_pub);
                    node.value = name.map(|n| (Owner::Container, n.to_string()));
                }
                Slot::Leave => unreachable!(),
            }
            for name in declares {
                if node.seed.is_empty() {
                    let declared = stated.types.get(&(path.clone(), name.clone()));
                    node.seed = declared.cloned().unwrap_or_default();
                }
                graph.modules[module].types.entry(name).or_insert(id);
            }
            if let Some((Owner::Free, name)) = &node.value {
                let named = graph.modules[module].functions.entry(name.clone());
                named.or_default().push(id);
            }
            graph.nodes.push(node);
        });
        graph
    }

    /// The module or the type `path` names from `module`, as far as the
    /// output declares it, and the segments past it.
    fn resolve<'p>(
        &self,
        path: &'p [String],
        module: usize,
        generics: &dyn Fn(&str) -> bool,
    ) -> Option<(Target, &'p [String])> {
        let mut at = module;
        let mut anchored = false;
        let mut rest = path;
        while let Some((first, more)) = rest.split_first() {
            match first.as_str() {
                "self" => {}
                "super" => at = self.modules[at].parent?,
                _ => break,
            }
            anchored = true;
            rest = more;
        }
        let (first, mut rest) = rest.split_first()?;
        if !anchored && generics(first) {
            return None;
        }
        // An enclosing module's names are in scope by its `use super::*`.
        let mut found = loop {
            let m = &self.modules[at];
            let child = m.children.get(first).map(|c| Target::Module(*c));
            let ty = m.types.get(first).map(|t| Target::Type(*t));
            let named = match rest.is_empty() {
                true => ty.or(child),
                false => child.or(ty),
            };
            match (named, m.parent) {
                (Some(named), _) => break named,
                (None, Some(parent)) if !anchored => at = parent,
                _ => return None,
            }
        };
        while let (Target::Module(m), Some((next, more))) = (&found, rest.split_first()) {
            let m = &self.modules[*m];
            let child = m.children.get(next).map(|c| Target::Module(*c));
            let ty = m.types.get(next).map(|t| Target::Type(*t));
            let Some(named) = (match more.is_empty() {
                true => ty.or(child),
                false => child.or(ty),
            }) else {
                break;
            };
            found = named;
            rest = more;
        }
        Some((found, rest))
    }

    /// The functions `name` calls from `module`, the nearest declared.
    fn functions(&self, name: &str, mut module: usize) -> &[usize] {
        loop {
            let m = &self.modules[module];
            match (m.functions.get(name), m.parent) {
                (Some(named), _) => return named,
                (None, Some(parent)) => module = parent,
                (None, None) => return &[],
            }
        }
    }

    /// Each item's references, as items.
    fn link(&mut self) {
        let generics: Vec<HashSet<String>> = (self.nodes.iter())
            .map(|n| {
                let outer = n.parent.map(|p| &self.nodes[p].generics);
                n.generics
                    .iter()
                    .chain(outer.into_iter().flatten())
                    .cloned()
                    .collect()
            })
            .collect();
        let first_type = |g: &Graph, paths: &[Named], module: usize, id: usize| {
            paths.iter().find_map(|p| {
                match g.resolve(&p.segments, module, &|name| generics[id].contains(name))? {
                    (Target::Type(t), _) => Some(t),
                    _ => None,
                }
            })
        };
        // The type each `impl` is of, then the type each callable is on.
        let of: Vec<Option<usize>> = (self.nodes.iter().enumerate())
            .map(|(id, n)| first_type(self, &n.self_ty, n.module, id))
            .collect();
        let mut on: HashMap<(usize, String), Vec<usize>> = HashMap::new();
        let mut owners: Vec<Option<usize>> = vec![None; self.nodes.len()];
        for (id, n) in self.nodes.iter().enumerate() {
            let Some((owner, name)) = &n.value else {
                continue;
            };
            let owner = match owner {
                Owner::Free => None,
                Owner::Container => n.parent.and_then(|p| of[p]),
                Owner::Type(path) => {
                    let named = [Named {
                        segments: path.clone(),
                        call: false,
                    }];
                    first_type(self, &named, n.module, id)
                }
                Owner::Among(paths) => first_type(self, paths, n.module, id),
            };
            owners[id] = owner;
            if let Some(owner) = owner {
                on.entry((owner, name.clone())).or_default().push(id);
            }
        }
        let mut links: Vec<(Vec<usize>, Vec<usize>, bool)> = Vec::with_capacity(self.nodes.len());
        for (id, n) in self.nodes.iter().enumerate() {
            let scoped = |name: &str| generics[id].contains(name);
            let own = n.parent.and_then(|p| of[p]).or(of[id]);
            let mut refs: Vec<usize> = Vec::new();
            let mut types: Vec<usize> = own.into_iter().collect();
            let mut allows = false;
            // What `name` is on the type `t`.
            let member = |t: usize, name: &str, refs: &mut Vec<usize>| {
                refs.extend(on.get(&(t, name.to_string())).into_iter().flatten());
                self.nodes[t].variants.iter().any(|v| v == name)
            };
            for p in &n.scan.paths {
                if p.segments[0] == "Self" {
                    if let (Some(own), Some(name)) = (own, p.segments.get(1)) {
                        allows |= member(own, name, &mut refs);
                    }
                    continue;
                }
                if p.call && p.segments.len() == 1 {
                    refs.extend(self.functions(&p.segments[0], n.module));
                }
                match self.resolve(&p.segments, n.module, &scoped) {
                    Some((Target::Type(t), rest)) => {
                        refs.push(t);
                        types.push(t);
                        if let Some(name) = rest.first() {
                            allows |= member(t, name, &mut refs);
                        }
                    }
                    Some((Target::Module(m), rest)) => {
                        let m = &self.modules[m];
                        allows |= m.node.is_some_and(|n| self.nodes[n].deprecated);
                        if let (true, [name]) = (p.call, rest) {
                            refs.extend(m.functions.get(name).into_iter().flatten());
                        }
                    }
                    None => {}
                }
            }
            if let Some(glob) = &n.glob {
                if let Some((Target::Module(m), [])) = self.resolve(glob, n.module, &scoped) {
                    refs.extend(self.modules[m].node);
                }
            }
            let parents: Vec<usize> = (n.scan.extends.iter())
                .filter_map(|p| match self.resolve(p, n.module, &scoped)? {
                    (Target::Type(t), _) => Some(t),
                    _ => None,
                })
                .collect();
            // A method is one of a type the item names, or of one that
            // type extends.
            if !n.scan.methods.is_empty() {
                let mut seen: HashSet<usize> = HashSet::new();
                while let Some(t) = types.pop() {
                    if !seen.insert(t) {
                        continue;
                    }
                    let of = &self.nodes[t];
                    // A struct's fields are read through it.
                    let fields = of.fields.then_some(&of.scan.paths).into_iter().flatten();
                    let held = fields.map(|p| &p.segments).chain(&of.scan.extends);
                    types.extend(held.filter_map(|p| {
                        match self.resolve(p, of.module, &|_| false)? {
                            (Target::Type(t), _) => Some(t),
                            _ => None,
                        }
                    }));
                    for name in &n.scan.methods {
                        allows |= member(t, name, &mut refs);
                    }
                }
            }
            refs.retain(|r| *r != id);
            refs.sort_unstable();
            refs.dedup();
            links.push((refs, parents, allows));
        }
        for (n, (refs, parents, allows)) in self.nodes.iter_mut().zip(links) {
            (n.refs, n.parents, n.allows) = (refs, parents, allows);
        }
        // The deprecated modules each item stands in, which deprecate it.
        let under = |g: &Graph, id: usize| {
            let outer = std::iter::successors(g.nodes[id].parent, |p| g.nodes[*p].parent);
            let deprecated =
                outer.filter(|p| g.nodes[*p].kind == Kind::Mod && g.nodes[*p].deprecated);
            deprecated.collect::<Vec<usize>>()
        };
        // The macro's expansion of an import names the type it is on, and
        // of a type those it extends, where no `allow` reaches: a module
        // holding one of them that the import is outside isn't deprecated.
        let mut kept: Vec<usize> = Vec::new();
        for (id, n) in self.nodes.iter().enumerate().filter(|(_, n)| n.foreign) {
            let on = owners[id].iter().chain(&n.parents);
            let outside = under(self, id);
            for t in on {
                kept.extend(under(self, *t).into_iter().filter(|m| !outside.contains(m)));
            }
        }
        for m in kept {
            self.nodes[m].deprecated = false;
            self.nodes[m].undeprecated = true;
        }
        for id in 0..self.nodes.len() {
            let outside = under(self, id);
            let deprecated = |r: &usize| {
                self.nodes[*r].deprecated || under(self, *r).iter().any(|m| !outside.contains(m))
            };
            let named = self.nodes[id].refs.iter().any(deprecated);
            // The macro's expansion of a deprecated import names it.
            let own = self.nodes[id].foreign && self.nodes[id].deprecated;
            self.nodes[id].allows |= named || own;
        }
    }

    /// Each item's gate: its features, its `impl`'s and those of every
    /// item it names. A module's and a block's is what all in it need.
    fn gate(&mut self) {
        let mut inside: Vec<Vec<usize>> = vec![Vec::new(); self.nodes.len()];
        for (id, n) in self.nodes.iter_mut().enumerate() {
            n.gate = n.seed.iter().cloned().collect();
            if let Some(parent) = n.parent {
                inside[parent].push(id);
            }
        }
        loop {
            let mut changed = false;
            for id in 0..self.nodes.len() {
                let n = &self.nodes[id];
                let container = n.parent.filter(|p| self.nodes[*p].kind == Kind::Impl);
                let mut gate = match n.kind {
                    Kind::Mod | Kind::Block => {
                        let mut gates = inside[id].iter().map(|i| &self.nodes[*i].gate);
                        let first = gates.next().cloned().unwrap_or_default();
                        gates.fold(first, |all, gate| &all & gate)
                    }
                    Kind::Impl | Kind::Leaf => n.gate.clone(),
                };
                if n.whole {
                    for i in &inside[id] {
                        gate.extend(self.nodes[*i].gate.iter().cloned());
                    }
                }
                for r in n.refs.iter().chain(&container) {
                    gate.extend(self.nodes[*r].gate.iter().cloned());
                }
                if gate != n.gate {
                    self.nodes[id].gate = gate;
                    changed = true;
                }
            }
            if !changed {
                return;
            }
        }
    }
}

enum Target {
    Module(usize),
    Type(usize),
}

/// The `[features]` table of the gates: what each feature enables.
pub(crate) struct Table(BTreeMap<String, Features>);

impl Table {
    /// Every feature each feature enables, itself included.
    fn enabled(&self) -> HashMap<&str, Features> {
        let all = |f: &String| {
            let mut all = Features::new();
            let mut next = vec![f.clone()];
            while let Some(f) = next.pop() {
                if all.insert(f.clone()) {
                    next.extend(self.0.get(&f).into_iter().flatten().cloned());
                }
            }
            all
        };
        self.0.keys().map(|f| (f.as_str(), all(f))).collect()
    }

    /// The table as a `Cargo.toml` states it, in the order of the names.
    pub(crate) fn toml(&self) -> String {
        let mut out = String::from("[features]\n");
        for (feature, enables) in &self.0 {
            let enables: Vec<String> = enables.iter().map(|f| format!("{f:?}")).collect();
            out.push_str(&format!("{feature} = [{}]\n", enables.join(", ")));
        }
        out
    }
}

/// `gate` less each feature another of it enables: of two that enable
/// each other, the first stays.
fn least(gate: &Features, enabled: &HashMap<&str, Features>) -> Features {
    let enables = |f: &String, g: &String| enabled.get(f.as_str()).is_some_and(|of| of.contains(g));
    let implied = |g: &String| {
        let by = |f: &&String| *f != g && enables(f, g) && !(enables(g, f) && g < *f);
        gate.iter().any(|f| by(&f))
    };
    gate.iter().filter(|g| !implied(g)).cloned().collect()
}

/// Whether `cargo` takes `name` as a feature's.
fn is_cargo_feature(name: &str) -> bool {
    let mut chars = name.chars();
    let first = chars
        .next()
        .is_some_and(|c| c.is_alphanumeric() || c == '_');
    first && chars.all(|c| c.is_alphanumeric() || matches!(c, '_' | '-' | '+' | '.'))
}

fn cfg(features: &Features) -> Option<Attribute> {
    let mut features = features.iter();
    let first = features.next()?;
    let rest: Vec<&String> = features.collect();
    Some(match rest.is_empty() {
        true => syn::parse_quote! { #[cfg(feature = #first)] },
        false => syn::parse_quote! { #[cfg(all(feature = #first #(, feature = #rest)*))] },
    })
}

/// What an item needs, as its doc says it.
fn requires(features: &Features) -> String {
    let names: Vec<String> = features.iter().map(|f| format!("`{f}`")).collect();
    match names.split_last() {
        Some((only, [])) => format!(" *This API requires the crate feature {only}.*"),
        Some((last, rest)) => format!(
            " *This API requires the crate features {} and {last}.*",
            rest.join(", ")
        ),
        None => String::new(),
    }
}

/// Gate each item of `file` on the features it needs, where `gates` asks
/// for them, and let each name what is deprecated. The table is what the
/// gates are written against: a feature a type states enables those of
/// the types it extends, and no gate repeats what another of its
/// features enables.
pub(crate) fn apply(
    file: &mut syn::File,
    stated: &Stated,
    gates: bool,
) -> anyhow::Result<Option<Table>> {
    let mut graph = Graph::collect(file, stated);
    graph.link();
    if gates {
        graph.gate();
    }
    let mut table = Table(BTreeMap::new());
    for n in &graph.nodes {
        for f in &n.seed {
            table.0.entry(f.clone()).or_default();
        }
        let (Some(own), false) = (n.seed.last(), n.parents.is_empty()) else {
            continue;
        };
        let extended = n.parents.iter().flat_map(|p| graph.nodes[*p].gate.iter());
        let enables: Features = extended.filter(|f| !n.seed.contains(f)).cloned().collect();
        table.0.entry(own.clone()).or_default().extend(enables);
    }
    let rejected: Vec<String> = (table.0.keys().filter(|f| !is_cargo_feature(f)))
        .map(|f| format!("`@feature({f:?})`"))
        .collect();
    if !rejected.is_empty() {
        anyhow::bail!(
            "{}: not a name `cargo` takes for a feature",
            rejected.join(", ")
        );
    }
    let enabled = table.enabled();
    let least: Vec<Features> = graph
        .nodes
        .iter()
        .map(|n| least(&n.gate, &enabled))
        .collect();
    // What the items around each already require.
    let around = |id: usize| {
        let mut all = Features::new();
        let mut at = graph.nodes[id].parent;
        while let Some(p) = at {
            let gate = graph.nodes[p].gate.iter();
            all.extend(
                gate.flat_map(|f| enabled.get(f.as_str()))
                    .flatten()
                    .cloned(),
            );
            at = graph.nodes[p].parent;
        }
        all
    };
    let mut next = 0;
    walk(&mut file.items, &mut |mut slot| {
        if matches!(slot, Slot::Leave) {
            return;
        }
        let id = next;
        next += 1;
        let n = &graph.nodes[id];
        let Some(attrs) = slot_attrs(&mut slot) else {
            return;
        };
        if n.kind == Kind::Leaf && n.documented && !least[id].is_empty() {
            let last = attrs.iter().rposition(|a| a.path().is_ident("doc"));
            let line = requires(&least[id]);
            let mut lines: Vec<Attribute> = Vec::new();
            if last.is_some() {
                lines.push(syn::parse_quote! { #[doc = ""] });
            }
            lines.push(syn::parse_quote! { #[doc = #line] });
            let at = last.map_or(0, |l| l + 1);
            attrs.splice(at..at, lines);
        }
        if n.undeprecated {
            attrs.retain(|a| !a.path().is_ident("deprecated"));
        }
        if n.allows {
            let docs = attrs.iter().rposition(|a| a.path().is_ident("doc"));
            let at = docs.map_or(0, |l| l + 1);
            attrs.insert(at, syn::parse_quote! { #[allow(deprecated)] });
        }
        let outer = around(id);
        let own: Features = least[id].difference(&outer).cloned().collect();
        if let Some(cfg) = cfg(&own) {
            attrs.insert(0, cfg);
        }
    });
    Ok(gates.then_some(table))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::GenerateOptions;

    const IR: &str = r#"ir 1;
@feature("streams") interface Stream { read(): str; }
@feature("r2") interface R2Object extends Stream { get key(): str; }
@feature("queues") class Message {
  new(id: str);
  body(): R2Object;
  attach(to: Target);
  all(): future<arr<R2Object>>;
  @feature("retries") retry(delay: f64);
}
interface Unfeatured extends R2Object { get extra(): f64; }
enum Target { R2Object(R2Object); Str(str); }
type Body = Target;
send(m: Message, to: R2Object, body: Body);
@feature("d1") query(sql: str): str;
@feature("d1") get version(): str;
@feature("d1") namespace D1 { interface Db { run(sql: str); } open(): Db; }
interface Plain { get n(): f64; }
"#;

    fn gated(ir: &str) -> (String, String) {
        let ir = ts_gen_abi::text::parse(ir).expect("the IR parses");
        let options = GenerateOptions::new().features(true);
        let made = crate::generate(ir, None, |_| {}, &options).expect("it generates");
        (made.rust, made.features.expect("the gates have a table"))
    }

    #[track_caller]
    fn has(out: &str, item: &str) {
        let flat = |s: &str| s.split_whitespace().collect::<Vec<_>>().join(" ");
        assert!(flat(out).contains(&flat(item)), "no `{item}` in:\n{out}");
    }

    #[test]
    fn an_item_is_gated_on_its_features_and_those_of_what_it_names() {
        let (out, _) = gated(IR);
        // A block is under what every item of it needs, and an item
        // under what it adds.
        has(
            &out,
            "#[cfg(feature = \"queues\")] #[wasm_bindgen] extern \"C\" {",
        );
        has(&out, "#[cfg(feature = \"r2\")] #[doc = \" *This API requires the crate features `queues` and `r2`.*\"] #[wasm_bindgen(method)] pub fn body(this: &Message) -> R2Object;");
        has(&out, "#[cfg(feature = \"retries\")] #[doc = \" *This API requires the crate features `queues` and `retries`.*\"] #[wasm_bindgen(method)] pub fn retry(this: &Message, delay: f64);");
        has(&out, "#[cfg(feature = \"r2\")] #[doc = \" *This API requires the crate features `queues` and `r2`.*\"] #[wasm_bindgen(method)] pub fn attach(this: &Message, to: &R2Object);");
        has(&out, "#[doc = \" *This API requires the crate feature `queues`.*\"] #[wasm_bindgen(method, js_name = \"attach\")] pub fn attach_with_str(this: &Message, to: &str);");
        // A type with no feature needs its parent's, and a function those
        // of its parameters.
        has(&out, "#[cfg(feature = \"r2\")] #[wasm_bindgen] extern \"C\" { #[doc = \" *This API requires the crate feature `r2`.*\"] # [wasm_bindgen (extends = R2Object ,");
        has(
            &out,
            "#[cfg(all(feature = \"queues\", feature = \"r2\"))] #[wasm_bindgen] extern \"C\" {",
        );
        has(&out, "#[cfg(feature = \"d1\")] pub mod d1 {");
        has(&out, "#[cfg(feature = \"d1\")] #[wasm_bindgen] extern \"C\" { #[doc = \" *This API requires the crate feature `d1`.*\"] #[allow(non_upper_case_globals)]");
        // What names no feature is under none.
        has(&out, "#[wasm_bindgen] extern \"C\" { # [wasm_bindgen (extends = Object , is_type_of = JsValue :: is_object)] #[derive(Debug, Clone, PartialEq, Eq)] pub type Plain;");
        assert!(!out.contains(FEATURE), "{out}");
    }

    #[test]
    fn a_feature_enables_those_of_the_types_its_own_extend() {
        let (out, table) = gated(IR);
        assert_eq!(
            table,
            "[features]\nd1 = []\nqueues = []\nr2 = [\"streams\"]\nretries = []\nstreams = []\n"
        );
        // So no gate names `streams` beside `r2`.
        assert!(!out.contains("feature = \"streams\")]\n#[wasm_bindgen]\nextern \"C\" {\n    #[doc = \" *This API requires the crate feature `r2`"), "{out}");
        assert!(!out.contains("`r2` and `streams`"), "{out}");
        let ir =
            "ir 1;\n@feature(\"a\") namespace N { @feature(\"b\") interface C extends .P {} }\n\
                  @feature(\"x\") interface G {}\ninterface P extends G {}";
        let (_, table) = gated(ir);
        assert_eq!(table, "[features]\na = []\nb = [\"x\"]\nx = []\n");
    }

    #[test]
    fn a_feature_gates_nothing_unless_asked() {
        let ir = ts_gen_abi::text::parse(IR).unwrap();
        let made = crate::generate(ir, None, |_| {}, &GenerateOptions::new()).unwrap();
        assert!(made.features.is_none());
        let gated = made.rust.contains("cfg(") || made.rust.contains("requires");
        assert!(!gated, "{}", made.rust);
    }

    #[test]
    fn a_name_cargo_rejects_fails_the_generation() {
        let ir = "ir 1;\n@feature(\"a b\") @feature(\"ok-1.2+x\") f();";
        let ir = ts_gen_abi::text::parse(ir).unwrap();
        let options = GenerateOptions::new().features(true);
        let err = crate::generate(ir.clone(), None, |_| {}, &options).unwrap_err();
        assert_eq!(
            err.to_string(),
            "`@feature(\"a b\")`: not a name `cargo` takes for a feature"
        );
        assert!(crate::generate(ir, None, |_| {}, &GenerateOptions::new()).is_ok());
    }

    #[test]
    fn a_deprecation_is_the_attribute_where_the_macro_passes_it_on() {
        let ir = r#"ir 1;
@deprecated("Use `New`.") class Old { @deprecated new(); get size(): f64; }
class New extends Old {
  @deprecated("Use `size`.") get length(): f64;
  @deprecated set length(value: f64);
  @deprecated static make(): New;
  run(); @deprecated("Pass a mode.") run(mode: str);
}
interface Options { @deprecated("Use `limit`.") get max(): f64?; @deprecated("Use `limit`.") set max(value: f64?); @js(object = { max = max }) new(max: f64?); }
@deprecated("Use `go`.") start(o: Old): Old;
@deprecated get version(): str;
@deprecated("Use `New`.") type Legacy = Old;
@deprecated namespace Gone { f(); }
enum Level: i32 { @deprecated("Use `High`.") Low = 0; High = 1; }
@deprecated("Use `Level`.") enum Mode { @js("a") A; @js("b") B; }
takes(o: Old, l: Legacy): Mode;
level(): Level;
"#;
        let out = crate::rust(ir, &GenerateOptions::new());
        // A type the macro expands says it in its doc.
        has(&out, "#[doc = \" **Deprecated:** Use `New`.\"] # [wasm_bindgen (extends = Object)] #[derive(Debug, Clone, PartialEq, Eq)] pub type Old;");
        has(&out, "#[doc = \" **Deprecated:** Use `Level`.\"] #[wasm_bindgen(private)] #[derive(Debug, Clone, Copy, PartialEq, Eq)] pub enum Mode {");
        has(
            &out,
            "#[doc = \" **Deprecated:** Use `High`.\"] Low = 0u32,",
        );
        // An import allows itself, which its expansion names.
        has(
            &out,
            "#[allow(deprecated)] #[deprecated] #[wasm_bindgen(constructor)] pub fn new() -> Old;",
        );
        has(&out, "#[allow(deprecated)] #[deprecated(note = \"Use `size`.\")] #[wasm_bindgen(method, getter)] pub fn length(this: &New) -> f64;");
        has(&out, "#[allow(deprecated)] #[deprecated] #[wasm_bindgen(method, setter)] pub fn set_length(this: &New, val: f64);");
        has(&out, "#[allow(deprecated)] #[deprecated] # [wasm_bindgen (static_method_of = New)] pub fn make() -> New;");
        // One overload alone.
        has(&out, "#[wasm_bindgen(method)] pub fn run(this: &New);");
        has(&out, "#[allow(deprecated)] #[deprecated(note = \"Pass a mode.\")] #[wasm_bindgen(method, js_name = \"run\")] pub fn run_with_mode(this: &New, mode: &str);");
        has(&out, "#[allow(deprecated)] #[deprecated(note = \"Use `go`.\")] pub fn start(o: &Old) -> Old;");
        has(&out, "#[allow(deprecated)] #[deprecated] #[allow(non_upper_case_globals)] #[wasm_bindgen(thread_local_v2)] pub static version: String;");
        has(
            &out,
            "#[deprecated(note = \"Use `New`.\")] #[allow(dead_code)] pub type Legacy = Old;",
        );
        has(&out, "#[deprecated] pub mod gone {");
        // A builder's method is deprecated as its setter is.
        has(
            &out,
            "#[deprecated(note = \"Use `limit`.\")] pub fn max(self, val: Option<f64>) -> Self {",
        );
        // An alias a signature reads through is not named by it.
        has(&out, "pub fn takes(o: &Old, l: &Old) -> Mode;");
    }

    #[test]
    fn an_impl_of_a_trait_is_gated_whole_on_what_its_items_name() {
        let ir = "ir 1;\n@feature(\"queues\") class Message {}\n\
                  interface Events { get message(): Message; get plain(): str; }\n\
                  class Target { on<K in keyof Events>(type: K, listener: fn(Events[K] = Any)); }";
        let (out, _) = gated(ir);
        has(&out, "#[cfg(feature = \"queues\")] impl MapKey<Events> for Message { type Value = super::Message;");
        has(&out, "impl Target { pub fn on_typed<K: MapKey<Events>>(");
    }

    #[test]
    fn a_method_called_on_a_field_is_one_of_the_fields_type() {
        let ir =
            "ir 1;\ninterface Options { @js(object) new(); get a(): f64?; set a(value: f64);\n\
                  @deprecated get b(): f64?; @deprecated set b(value: f64); }";
        let out = crate::rust(ir, &GenerateOptions::new());
        has(&out, "#[allow(deprecated)] #[deprecated] pub fn b(self, val: f64) -> Self { self.inner.set_b(val); self }");
        has(
            &out,
            "impl OptionsBuilder { pub fn a(self, val: f64) -> Self {",
        );
    }

    #[test]
    fn a_module_the_macro_names_a_type_of_from_outside_is_not_deprecated() {
        let ir =
            "ir 1;\n@deprecated namespace Gone { class Base {} }\nclass Child extends Gone.Base {}";
        let out = crate::rust(ir, &GenerateOptions::new());
        assert!(!out.contains("deprecated"), "{out}");
        let ir = "ir 1;\n@deprecated namespace Gone { class Base {} class Child extends Base {} }\nf(b: Gone.Base);";
        let out = crate::rust(ir, &GenerateOptions::new());
        has(&out, "#[deprecated] pub mod gone {");
        has(&out, "#[allow(deprecated)] pub fn f(b: &gone::Base);");
    }

    #[test]
    fn a_scan_reads_paths_calls_and_the_values_of_the_macros_attribute() {
        let scan = Scan::of(quote! {
            #[doc = "Foo"]
            #[wasm_bindgen(method, extends = a::Parent, static_method_of = Owner, js_name = "x")]
            pub fn name<'a>(this: &'a Thing, n: super::Other<Inner>, e: ::web_sys::Blob) -> Result<Made, JsValue> {
                let out = Self::__name(n).field.call::<T>(helper(Enum::Arm));
                matches!(out, Made { inner: x })
            }
        });
        let paths: Vec<String> = scan.paths.iter().map(|p| p.segments.join("::")).collect();
        assert_eq!(
            paths,
            [
                "a::Parent",
                "Owner",
                "Thing",
                "super::Other",
                "Inner",
                "Result",
                "Made",
                "JsValue",
                "Self::__name",
                "n",
                "T",
                "helper",
                "Enum::Arm",
                "out",
                "Made",
                "x"
            ]
        );
        let called = scan.paths.iter().filter(|p| p.call);
        let called: Vec<String> = called.map(|p| p.segments.join("::")).collect();
        assert_eq!(called, ["Self::__name", "helper"]);
        assert_eq!(scan.methods, ["call"]);
        assert_eq!(scan.extends, [["a", "Parent"]]);
        assert_eq!(scan.static_of, Some(vec!["Owner".to_string()]));
        assert_eq!(scan.flags, ["method"]);
    }
}
