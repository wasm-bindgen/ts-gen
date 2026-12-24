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
use quote::quote;
use syn::visit::Visit;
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
    /// Every feature stated, of what has no item too.
    pub all: BTreeSet<String>,
}

/// `#[__feature("a", "b")]`, or nothing for no feature.
pub(crate) fn feature_attr(features: &[String]) -> TokenStream {
    if features.is_empty() {
        return quote! {};
    }
    let name = quote::format_ident!("{FEATURE}");
    quote! { #[#name(#(#features),*)] }
}

/// A path as the output writes it, and where.
#[derive(Clone, Debug)]
struct Named {
    segments: Vec<String>,
    /// It is called: `path(..)`.
    call: bool,
    /// It stands for a value: one segment of it is a function's name,
    /// and no type's.
    value: bool,
}

/// What a method is called on.
#[derive(Clone, Debug)]
enum On {
    /// `self`.
    Own,
    /// `self.field`.
    Field(String),
    /// A parameter or a `let` of a stated type, by the path of that type.
    Types(Vec<Named>),
    /// What `path(..)` returns.
    Call(Named),
    /// What `.name(..)` returns, called on another.
    Method(String, Box<On>),
    /// An expression whose type isn't stated: any type the item names.
    Any,
}

/// What an item names, read from its syntax: a declared name, a field's,
/// a variant's or a local's is none of them.
#[derive(Default)]
struct Scan {
    paths: Vec<Named>,
    /// `.name(..)`, and what it is called on.
    methods: Vec<(String, On)>,
    /// `#[wasm_bindgen(extends = ..)]`.
    extends: Vec<Vec<String>>,
    /// `#[wasm_bindgen(static_method_of = ..)]`.
    static_of: Option<Vec<String>>,
    /// The bare entries of `#[wasm_bindgen(..)]`.
    flags: Vec<String>,
    /// The locals bound so far, each as what a method called on it is on.
    locals: HashMap<String, On>,
}

/// The words of a macro's arguments that are no name.
const KEYWORDS: &[&str] = &[
    "as", "async", "await", "break", "const", "continue", "dyn", "else", "enum", "extern", "false",
    "fn", "for", "if", "impl", "in", "let", "loop", "match", "mod", "move", "mut", "pub", "ref",
    "return", "self", "static", "struct", "trait", "true", "type", "unsafe", "use", "where",
    "while",
];

impl Scan {
    fn item(item: &Item) -> Scan {
        let mut scan = Scan::default();
        scan.visit_item(item);
        scan
    }

    fn foreign(item: &ForeignItem) -> Scan {
        let mut scan = Scan::default();
        scan.visit_foreign_item(item);
        scan
    }

    fn member(item: &ImplItem) -> Scan {
        let mut scan = Scan::default();
        scan.visit_impl_item(item);
        scan
    }

    /// The paths of a type.
    fn ty(ty: &syn::Type) -> Vec<Named> {
        let mut scan = Scan::default();
        scan.visit_type(ty);
        scan.paths
    }

    /// The path of the type a value of `ty` is of: `Sum` of `&Sum`, and
    /// `Option` of `Option<Sum>`, whose methods are not `Sum`'s.
    fn head(ty: &syn::Type) -> Vec<Named> {
        match ty {
            syn::Type::Reference(r) => Scan::head(&r.elem),
            syn::Type::Paren(p) => Scan::head(&p.elem),
            syn::Type::Group(g) => Scan::head(&g.elem),
            syn::Type::Path(p) if p.qself.is_none() && p.path.leading_colon.is_none() => {
                let segments = p.path.segments.iter().map(|s| s.ident.to_string());
                vec![Named {
                    segments: segments.collect(),
                    call: false,
                    value: false,
                }]
            }
            _ => Vec::new(),
        }
    }

    /// The path of the type a function returns.
    fn made(sig: &syn::Signature) -> Vec<Named> {
        match &sig.output {
            syn::ReturnType::Type(_, made) => Scan::head(made),
            syn::ReturnType::Default => Vec::new(),
        }
    }

    fn path(&mut self, path: &syn::Path, call: bool, value: bool) {
        let segments: Vec<String> = path.segments.iter().map(|s| s.ident.to_string()).collect();
        let local = value && segments.len() == 1 && self.local(&segments[0]);
        // `::path` is another crate's.
        if path.leading_colon.is_none() && !local {
            self.paths.push(Named {
                segments,
                call,
                value,
            });
        }
        for segment in &path.segments {
            self.visit_path_arguments(&segment.arguments);
        }
    }

    fn local(&self, name: &str) -> bool {
        name == "self" || self.locals.contains_key(name)
    }

    /// What the receiver of a method call is, where its type is stated.
    fn receiver(&self, e: &syn::Expr) -> On {
        match e {
            syn::Expr::Paren(e) => self.receiver(&e.expr),
            syn::Expr::Reference(e) => self.receiver(&e.expr),
            syn::Expr::Unary(e) if matches!(e.op, syn::UnOp::Deref(_)) => self.receiver(&e.expr),
            syn::Expr::Path(e) if e.path.is_ident("self") => On::Own,
            syn::Expr::Path(e) => {
                let name = e.path.get_ident().map(|id| id.to_string());
                let bound = name.and_then(|name| self.locals.get(&name));
                bound.cloned().unwrap_or(On::Any)
            }
            syn::Expr::Call(e) => match &*e.func {
                syn::Expr::Path(f) if f.qself.is_none() && f.path.leading_colon.is_none() => {
                    let segments = f.path.segments.iter().map(|s| s.ident.to_string());
                    On::Call(Named {
                        segments: segments.collect(),
                        call: true,
                        value: true,
                    })
                }
                _ => On::Any,
            },
            syn::Expr::MethodCall(e) => {
                On::Method(e.method.to_string(), Box::new(self.receiver(&e.receiver)))
            }
            syn::Expr::Field(e) => match (&*e.base, &e.member) {
                (syn::Expr::Path(base), syn::Member::Named(field))
                    if base.path.is_ident("self") =>
                {
                    On::Field(field.to_string())
                }
                _ => On::Any,
            },
            _ => On::Any,
        }
    }

    /// A macro's arguments, which have no syntax to read: each path of
    /// them, a word before `:` or `!` and a local aside.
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
                    // `name: T` binds a name, as `name!` runs a macro.
                    let binds = punct(i, ':') && (!punct(i + 1, ':') || punct(i + 2, ':'));
                    let word = KEYWORDS.contains(&segments[0].as_str());
                    let one = segments.len() == 1;
                    let bound = one && (punct(i, '!') || binds || word || self.local(&segments[0]));
                    if after_dot {
                        if call || colons(i) {
                            self.methods.push((segments.swap_remove(0), On::Any));
                        }
                    } else if !bound {
                        self.paths.push(Named {
                            segments,
                            call,
                            value: false,
                        });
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

    /// The entries of a `#[wasm_bindgen(..)]`: the value of one names a
    /// Rust item. A comma between a path's `<` and `>` is of its
    /// arguments, `extends = Map<K, V>`.
    fn entries(&mut self, tokens: TokenStream) {
        let mut entry: Vec<TokenTree> = Vec::new();
        let mut entries = Vec::new();
        let mut depth = 0usize;
        // The `>` of `->` closes nothing.
        let mut arrow = false;
        for t in tokens {
            let punct = match &t {
                TokenTree::Punct(p) => Some(p.as_char()),
                _ => None,
            };
            match punct {
                Some(',') if depth == 0 => {
                    entries.push(std::mem::take(&mut entry));
                    continue;
                }
                Some('<') => depth += 1,
                Some('>') if !arrow => depth = depth.saturating_sub(1),
                _ => {}
            }
            arrow = punct == Some('-');
            entry.push(t);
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
            self.shape(value);
            let first = self.paths.get(from).map(|p| p.segments.clone());
            match key.as_str() {
                "extends" => self.extends.extend(first),
                "static_method_of" => self.static_of = first,
                _ => {}
            }
        }
    }

    /// The value of an entry: a path, or the object type an `is_type_of`
    /// tests, `{ key, body: Class }`, of which a property's name is none.
    fn shape(&mut self, tokens: TokenStream) {
        let mut run: Vec<TokenTree> = Vec::new();
        for t in tokens {
            match t {
                TokenTree::Group(g) if g.delimiter() == Delimiter::Brace => {
                    self.tokens(std::mem::take(&mut run).into_iter().collect());
                    let mut property = true;
                    let mut of: Vec<TokenTree> = Vec::new();
                    for t in g.stream() {
                        match &t {
                            TokenTree::Punct(p) if p.as_char() == ',' => {
                                self.shape(std::mem::take(&mut of).into_iter().collect());
                                property = true;
                            }
                            TokenTree::Punct(p) if p.as_char() == ':' && property => {
                                property = false
                            }
                            _ if property => {}
                            _ => of.push(t),
                        }
                    }
                    self.shape(of.into_iter().collect());
                }
                TokenTree::Group(g) => {
                    self.tokens(std::mem::take(&mut run).into_iter().collect());
                    self.shape(g.stream());
                }
                t => run.push(t),
            }
        }
        self.tokens(run.into_iter().collect());
    }
}

impl<'ast> Visit<'ast> for Scan {
    fn visit_attribute(&mut self, a: &'ast Attribute) {
        if let (true, syn::Meta::List(list)) = (a.path().is_ident("wasm_bindgen"), &a.meta) {
            self.entries(list.tokens.clone());
        }
    }

    fn visit_path(&mut self, path: &'ast syn::Path) {
        self.path(path, false, false);
    }

    fn visit_expr_path(&mut self, e: &'ast syn::ExprPath) {
        if let Some(qself) = &e.qself {
            self.visit_type(&qself.ty);
        }
        self.path(&e.path, false, true);
    }

    fn visit_expr_call(&mut self, e: &'ast syn::ExprCall) {
        match &*e.func {
            syn::Expr::Path(f) if f.qself.is_none() => self.path(&f.path, true, true),
            f => self.visit_expr(f),
        }
        e.args.iter().for_each(|a| self.visit_expr(a));
    }

    fn visit_expr_method_call(&mut self, e: &'ast syn::ExprMethodCall) {
        let on = self.receiver(&e.receiver);
        self.methods.push((e.method.to_string(), on));
        self.visit_expr(&e.receiver);
        if let Some(turbofish) = &e.turbofish {
            self.visit_angle_bracketed_generic_arguments(turbofish);
        }
        e.args.iter().for_each(|a| self.visit_expr(a));
    }

    fn visit_macro(&mut self, m: &'ast syn::Macro) {
        self.tokens(m.tokens.clone());
    }

    fn visit_local(&mut self, l: &'ast syn::Local) {
        l.attrs.iter().for_each(|a| self.visit_attribute(a));
        if let Some(init) = &l.init {
            self.visit_expr(&init.expr);
            if let Some((_, diverge)) = &init.diverge {
                self.visit_expr(diverge);
            }
        }
        self.visit_pat(&l.pat);
        if let (syn::Pat::Ident(id), Some(init)) = (&l.pat, &l.init) {
            let on = self.receiver(&init.expr);
            self.locals.insert(id.ident.to_string(), on);
        }
    }

    fn visit_pat_ident(&mut self, p: &'ast syn::PatIdent) {
        self.locals.insert(p.ident.to_string(), On::Any);
        if let Some((_, sub)) = &p.subpat {
            self.visit_pat(sub);
        }
    }

    fn visit_pat_type(&mut self, p: &'ast syn::PatType) {
        self.visit_pat(&p.pat);
        self.visit_type(&p.ty);
        if let syn::Pat::Ident(id) = &*p.pat {
            let on = On::Types(Scan::head(&p.ty));
            self.locals.insert(id.ident.to_string(), on);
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
    /// A struct's fields, each by the path of its type.
    fields: HashMap<String, Vec<Named>>,
    /// The path of the type a function returns.
    made: Vec<Named>,
    /// A `type` alias, which is its target.
    alias: bool,
    /// It isn't `pub`: it is there for the items that name it.
    private: bool,
    /// `wasm_bindgen` expands it into items that name what it names.
    expanded: bool,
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
    /// It states a deprecation the output can't keep.
    undeprecated: bool,
    gate: Features,
    /// What it is compiled under: any of these, each all of its
    /// features. Its gate, or for a private item the gates of the items
    /// it is there for, and for a module or a block what all in it are.
    when: Vec<Features>,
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
pub(crate) fn uses(
    tree: &syn::UseTree,
    path: &mut Vec<String>,
    out: &mut Vec<(Vec<String>, Option<String>)>,
) {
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
            let mut expanded = false;
            if let Some(attrs) = slot_attrs(&mut slot) {
                attrs.retain(|a| {
                    expanded |= a.path().is_ident("wasm_bindgen");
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
                fields: HashMap::new(),
                made: Vec::new(),
                alias: matches!(slot, Slot::Item(Item::Type(_))),
                private: false,
                expanded: matches!(slot, Slot::Foreign(_)) || expanded,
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
                when: Vec::new(),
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
                    node.self_ty = Scan::ty(&i.self_ty);
                    node.scan.visit_generics(&i.generics);
                    node.scan.visit_type(&i.self_ty);
                    if let Some((_, of, _)) = &i.trait_ {
                        node.scan.visit_path(of);
                    }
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
                                    value: false,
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
                    node.private = vis.is_some_and(|vis| !is_pub(vis));
                    if let Item::Fn(f) = item {
                        node.value = Some((Owner::Free, f.sig.ident.to_string()));
                        node.made = Scan::made(&f.sig);
                    }
                    if let Item::Struct(s) = item {
                        let named = |(i, f): (usize, &syn::Field)| {
                            let name = f.ident.as_ref().map(|id| id.to_string());
                            (name.unwrap_or(i.to_string()), Scan::head(&f.ty))
                        };
                        node.fields = s.fields.iter().enumerate().map(named).collect();
                    }
                    if let Item::Enum(e) = item {
                        let deprecated = |v: &&syn::Variant| {
                            v.attrs.iter().any(|a| a.path().is_ident("deprecated"))
                        };
                        node.variants = (e.variants.iter().filter(deprecated))
                            .map(|v| v.ident.to_string())
                            .collect();
                    }
                    node.scan = Scan::item(item);
                }
                Slot::Foreign(item) => {
                    node.scan = Scan::foreign(item);
                    let vis = match item {
                        ForeignItem::Type(t) => {
                            declares.push(t.ident.to_string());
                            node.generics.extend(type_params(&t.generics));
                            Some(&t.vis)
                        }
                        ForeignItem::Fn(f) => {
                            node.generics.extend(type_params(&f.sig.generics));
                            let has = |flag: &str| node.scan.flags.iter().any(|f| f == flag);
                            let this = f.sig.inputs.first().and_then(|arg| match arg {
                                syn::FnArg::Typed(this) => Some(Scan::ty(&this.ty)),
                                syn::FnArg::Receiver(_) => None,
                            });
                            let made = match &f.sig.output {
                                syn::ReturnType::Type(_, made) => Scan::ty(made),
                                syn::ReturnType::Default => Vec::new(),
                            };
                            let owner = match (&node.scan.static_of, this) {
                                (Some(of), _) => Owner::Type(of.clone()),
                                (None, Some(this)) if has("method") => Owner::Among(this),
                                _ if has("constructor") => Owner::Among(made),
                                _ => Owner::Free,
                            };
                            node.value = Some((owner, f.sig.ident.to_string()));
                            node.made = Scan::made(&f.sig);
                            Some(&f.vis)
                        }
                        ForeignItem::Static(s) => Some(&s.vis),
                        _ => None,
                    };
                    node.documented = vis.is_some_and(is_pub);
                    node.private = vis.is_some_and(|vis| !is_pub(vis));
                }
                Slot::Impl(item) => {
                    node.scan = Scan::member(item);
                    let (name, vis) = match item {
                        ImplItem::Fn(f) => {
                            node.generics.extend(type_params(&f.sig.generics));
                            node.made = Scan::made(&f.sig);
                            (Some(&f.sig.ident), Some(&f.vis))
                        }
                        ImplItem::Const(c) => (Some(&c.ident), Some(&c.vis)),
                        _ => (None, None),
                    };
                    node.documented = vis.is_some_and(is_pub);
                    // An item of a trait's `impl` is as public as the trait.
                    let of_trait = parent.is_some_and(|p| graph.nodes[p].whole);
                    node.private = vis.is_some_and(|vis| !is_pub(vis)) && !of_trait;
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
                        value: false,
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
                if let ([name], true) = (p.segments.as_slice(), p.call || p.value) {
                    refs.extend(self.functions(name, n.module));
                    // A value of one segment that isn't called is no type.
                    if !p.call {
                        continue;
                    }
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
                        if let (true, [name]) = (p.call || p.value, rest) {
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
            // A method is one of the type it is called on, or of one that
            // type extends.
            let cx = Cx {
                own,
                module: n.module,
                scoped: &scoped,
                methods: &on,
                owners: &owners,
                generics: &generics,
            };
            for (name, on) in &n.scan.methods {
                let (from, any) = match self.receiver(on, &cx) {
                    Some(from) => (from, false),
                    // Unstated, so any type the item names.
                    None => (types.clone(), true),
                };
                for t in self.supers(from, any) {
                    allows |= member(t, name, &mut refs);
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
        // What the macro expands an item into names what the item does
        // where no `allow` reaches: the type an import is on, those a
        // type extends, the payloads of an enum. Neither one of those nor
        // a module that holds one, and that the item is outside, is
        // deprecated.
        let mut kept: Vec<usize> = Vec::new();
        for (id, n) in self.nodes.iter().enumerate().filter(|(_, n)| n.expanded) {
            let named: Vec<usize> = match n.foreign {
                true => owners[id].iter().chain(&n.parents).copied().collect(),
                false => n.refs.clone(),
            };
            let outside = under(self, id);
            for t in named {
                kept.extend(under(self, t).into_iter().filter(|m| !outside.contains(m)));
                kept.extend(self.nodes[t].deprecated.then_some(t));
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

    /// The types `paths` name from `module` that the output declares.
    fn types(
        &self,
        paths: &[Named],
        module: usize,
        own: Option<usize>,
        scoped: &dyn Fn(&str) -> bool,
    ) -> Vec<usize> {
        let ty = |p: &Named| match p.segments[0].as_str() {
            "Self" => own,
            _ => match self.resolve(&p.segments, module, scoped)? {
                (Target::Type(t), _) => Some(t),
                _ => None,
            },
        };
        paths.iter().filter_map(ty).collect()
    }

    /// `from` and the types whose methods a value of one has: those it
    /// extends and what an alias is of, and with `fields` those of a
    /// struct's fields.
    fn supers(&self, mut from: Vec<usize>, fields: bool) -> Vec<usize> {
        let mut seen: Vec<usize> = Vec::new();
        while let Some(t) = from.pop() {
            if seen.contains(&t) {
                continue;
            }
            seen.push(t);
            let of = &self.nodes[t];
            let extends = of.scan.extends.iter().map(|path| Named {
                segments: path.clone(),
                call: false,
                value: false,
            });
            let mut paths: Vec<Named> = extends.collect();
            if of.alias {
                paths.extend(of.scan.paths.iter().cloned());
            }
            if fields {
                paths.extend(of.fields.values().flatten().cloned());
            }
            from.extend(self.types(&paths, of.module, None, &|_| false));
        }
        seen
    }

    /// The types a method called on `on` is one of, as far as the output
    /// declares them: none where `on` doesn't say what it is.
    fn receiver(&self, on: &On, cx: &Cx<'_>) -> Option<Vec<usize>> {
        let made = |fns: &[usize]| -> Option<Vec<usize>> {
            let of = |f: &usize| {
                let n = &self.nodes[*f];
                let scoped = |name: &str| cx.generics[*f].contains(name);
                self.types(&n.made, n.module, cx.owners[*f], &scoped)
            };
            (!fns.is_empty()).then(|| fns.iter().flat_map(of).collect())
        };
        match on {
            On::Own => Some(vec![cx.own?]),
            On::Field(f) => {
                let of = &self.nodes[cx.own?];
                Some(self.types(of.fields.get(f)?, of.module, None, &|_| false))
            }
            On::Types(paths) => Some(self.types(paths, cx.module, cx.own, cx.scoped)),
            On::Call(path) => match path.segments.as_slice() {
                [name] => made(self.functions(name, cx.module)),
                [of, name] if of == "Self" => made(cx.methods.get(&(cx.own?, name.clone()))?),
                segments => match self.resolve(segments, cx.module, cx.scoped)? {
                    (Target::Type(t), [name]) => made(cx.methods.get(&(t, name.clone()))?),
                    (Target::Module(m), [name]) => made(self.modules[m].functions.get(name)?),
                    _ => None,
                },
            },
            On::Method(name, on) => {
                let from = self.supers(self.receiver(on, cx)?, false);
                let named = from
                    .iter()
                    .flat_map(|t| cx.methods.get(&(*t, name.clone())));
                made(&named.flatten().copied().collect::<Vec<usize>>())
            }
            On::Any => None,
        }
    }

    /// Each item's gate: its features, its `impl`'s and those of every
    /// item it names. A module's and a block's is what all in it need,
    /// and a private item is there with any of the items it is for.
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
                break;
            }
        }
        let mut users: Vec<Vec<usize>> = vec![Vec::new(); self.nodes.len()];
        for (id, n) in self.nodes.iter().enumerate() {
            n.refs.iter().for_each(|r| users[*r].push(id));
        }
        let private = |id: &usize| self.nodes[*id].private;
        for id in (0..self.nodes.len()).filter(private).collect::<Vec<_>>() {
            // Through the private items between, the gate of each that
            // isn't: every one of them needs what this one does.
            let mut gates: BTreeSet<Features> = BTreeSet::new();
            let mut seen: HashSet<usize> = HashSet::from([id]);
            let mut from = users[id].clone();
            while let Some(user) = from.pop() {
                if !seen.insert(user) {
                    continue;
                }
                match self.nodes[user].private {
                    true => from.extend(&users[user]),
                    false => drop(gates.insert(self.nodes[user].gate.clone())),
                }
            }
            let fewest = |gate: &&Features| !gates.iter().any(|g| g != *gate && g.is_subset(gate));
            self.nodes[id].when = gates.iter().filter(fewest).cloned().collect();
        }
        // An item comes before what is in it.
        for id in (0..self.nodes.len()).rev() {
            let n = &self.nodes[id];
            let when = match n.kind {
                Kind::Mod | Kind::Block => {
                    let mut inner = inside[id].iter().map(|i| &self.nodes[*i].when);
                    match inner.next() {
                        None => vec![Features::new()],
                        Some(first) if inner.clone().all(|when| when == first) => first.clone(),
                        Some(first) => {
                            vec![inner.fold(common(first), |all, when| &all & &common(when))]
                        }
                    }
                }
                Kind::Impl | Kind::Leaf if n.when.is_empty() => vec![n.gate.clone()],
                Kind::Impl | Kind::Leaf => continue,
            };
            self.nodes[id].when = when;
        }
    }
}

/// The features every gate of `when` has.
fn common(when: &[Features]) -> Features {
    let mut gates = when.iter();
    let first = gates.next().cloned().unwrap_or_default();
    gates.fold(first, |all, gate| &all & gate)
}

enum Target {
    Module(usize),
    Type(usize),
}

/// The item a receiver is read in.
struct Cx<'g> {
    /// The type its `impl` is of.
    own: Option<usize>,
    module: usize,
    scoped: &'g dyn Fn(&str) -> bool,
    /// The callables of each type, by name.
    methods: &'g HashMap<(usize, String), Vec<usize>>,
    /// The type each callable is on.
    owners: &'g [Option<usize>],
    generics: &'g [HashSet<String>],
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
        // A name `cargo` takes has nothing a TOML string escapes, and
        // is a bare key only of ASCII letters, digits, `_` and `-`.
        let bare = |c: char| c.is_ascii_alphanumeric() || matches!(c, '_' | '-');
        for (feature, enables) in &self.0 {
            let enables: Vec<String> = enables.iter().map(|f| format!("\"{f}\"")).collect();
            let key = match feature.chars().all(bare) {
                true => feature.clone(),
                false => format!("\"{feature}\""),
            };
            out.push_str(&format!("{key} = [{}]\n", enables.join(", ")));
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

/// `#[cfg(..)]` of any of `gates`, each all of its features: nothing
/// where one of them asks for none.
fn cfg(gates: &[Features]) -> Option<Attribute> {
    let all = |gate: &Features| {
        let features: Vec<&String> = gate.iter().collect();
        match features.as_slice() {
            [one] => quote! { feature = #one },
            features => quote! { all(#(feature = #features),*) },
        }
    };
    match gates {
        [gate] if !gate.is_empty() => {
            let gate = all(gate);
            Some(syn::parse_quote! { #[cfg(#gate)] })
        }
        gates if gates.len() > 1 && gates.iter().all(|gate| !gate.is_empty()) => {
            let gates = gates.iter().map(all);
            Some(syn::parse_quote! { #[cfg(any(#(#gates),*))] })
        }
        _ => None,
    }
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
    for f in &stated.all {
        table.0.entry(f.clone()).or_default();
    }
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
    if table.0.contains_key("default") {
        anyhow::bail!(
            "`@feature(\"default\")`: the feature `cargo` enables with no feature asked for"
        );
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
    // What the items around each already require, and the gates of
    // each less those.
    let around = |id: usize| {
        let mut all = Features::new();
        let outer = std::iter::successors(graph.nodes[id].parent, |p| graph.nodes[*p].parent);
        for p in outer {
            let gate = common(&graph.nodes[p].when);
            let enabled = gate.iter().flat_map(|f| enabled.get(f.as_str()));
            all.extend(enabled.flatten().cloned());
        }
        all
    };
    let own = |id: usize| -> Vec<Features> {
        let n = &graph.nodes[id];
        let mut outer = std::iter::successors(n.parent, |p| graph.nodes[*p].parent);
        if n.when.len() > 1 && outer.any(|p| graph.nodes[p].when == n.when) {
            return Vec::new();
        }
        let outer = around(id);
        let less = |gate: &Features| -> Features {
            let gate = self::least(gate, &enabled);
            gate.difference(&outer).cloned().collect()
        };
        let gates: BTreeSet<Features> = n.when.iter().map(less).collect();
        gates.into_iter().collect()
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
        let cfg = cfg(&own(id));
        attrs.splice(0..0, cfg);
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
        has(&out, "#[cfg(feature = \"d1\")] #[wasm_bindgen] extern \"C\" { #[doc = \" *This API requires the crate feature `d1`.*\"] #[wasm_bindgen(getter)] pub fn version() -> String;");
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
        // What TOML takes no bare key of is quoted.
        let (_, table) = gated("ir 1;\n@feature(\"v1.2\") f();\n@feature(\"x+y\") g();\n@feature(\"été\") h();\n@feature(\"_z-9\") i();");
        assert_eq!(
            table,
            "[features]\n_z-9 = []\n\"v1.2\" = []\n\"x+y\" = []\n\"été\" = []\n"
        );
        let ir = ts_gen_abi::text::parse("ir 1;\n@feature(\"default\") f();").unwrap();
        let err = crate::generate(ir, None, |_| {}, &options).unwrap_err();
        assert_eq!(
            err.to_string(),
            "`@feature(\"default\")`: the feature `cargo` enables with no feature asked for"
        );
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
        has(&out, "#[allow(deprecated)] #[deprecated] #[wasm_bindgen(getter)] pub fn version() -> String;");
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
    fn a_variant_named_as_a_featured_type_names_no_type() {
        let ir = r#"ir 1;
@feature("blob") class Blob { get size(): f64; }
@feature("streams") class ReadableStream { get locked(): bool; }
enum BodyKind { @js("blob") Blob; @js("text") Text; @js("readable-stream") ReadableStream; }
enum Kind: i32 { Blob = 1; }
interface Response { get kind(): BodyKind; set kind(value: BodyKind); get code(): Kind; }
"#;
        let (out, _) = gated(ir);
        assert_eq!(out.matches("#[cfg(").count(), 2, "{out}");
        assert_eq!(
            out.matches("requires the crate feature").count(),
            4,
            "{out}"
        );
        has(&out, "#[wasm_bindgen(private)] #[derive(Debug, Clone, Copy, PartialEq, Eq)] pub enum BodyKind {");
    }

    #[test]
    fn a_method_is_one_of_the_type_it_is_called_on() {
        let ir = r#"ir 1;
@feature("d1") interface Statement { @js(object) new(); get build(): f64?; set build(value: f64); }
interface Options { @js(object) new(); get limit(): f64?; set limit(value: f64); }
"#;
        let (out, _) = gated(ir);
        // `OptionsBuilder::build` is not `Statement::build`.
        has(&out, "impl OptionsBuilder { pub fn limit(self, val: f64) -> Self { self.inner.set_limit(val); self } #[doc = \" The [`Options`] built.\"] pub fn build(self) -> Options {");
        assert_eq!(out.matches("#[cfg(").count(), 6, "{out}");
        // `Option::map` on what `__salt` returns is not `Algo::map`.
        let ir =
            "ir 1;\nwith std;\ninterface Algo { get salt(): buffer?; @feature(\"x\") map(): f64; }";
        let (out, _) = gated(ir);
        has(&out, "impl Algo { pub fn salt(&self) -> Option<Vec<u8>> { let v = self.__salt(); v.map(|v| __ts_gen_buffer_bytes(&v)) }");
        assert_eq!(out.matches("#[cfg(").count(), 1, "{out}");
    }

    #[test]
    fn a_private_item_is_gated_on_any_of_what_uses_it() {
        let ir = r#"ir 1;
with std;
@feature("r2") class R2Body { bytes(): buffer; }
@feature("d1") class D1Blob { bytes(): buffer; }
interface Sum { @js(object = { key = key, body = body }) new(key: str, body: R2Body); get key(): str; get body(): R2Body; }
"#;
        let (out, _) = gated(ir);
        has(
            &out,
            "#[cfg(any(feature = \"d1\", feature = \"r2\"))] fn __ts_gen_buffer_bytes(",
        );
        has(&out, "#[cfg(any(feature = \"d1\", feature = \"r2\"))] #[wasm_bindgen] extern \"C\" { #[wasm_bindgen(js_name = \"Uint8Array\")] type __TsGenBytes;");
        // A setter only the factory calls.
        has(&out, "#[cfg(feature = \"r2\")] #[wasm_bindgen] extern \"C\" { #[wasm_bindgen(method, setter)] fn set_key(this: &Sum, val: &str);");
        has(
            &out,
            "#[wasm_bindgen(method, getter)] pub fn key(this: &Sum) -> String;",
        );
        // One an ungated item uses is under no gate.
        let ir = format!("{ir}class Plain {{ bytes(): buffer; }}");
        let (out, _) = gated(&ir);
        assert!(!out.contains("#[cfg(any("), "{out}");
        has(&out, "} fn __ts_gen_buffer_bytes(");
    }

    #[test]
    fn a_converted_enum_says_it_is_deprecated_in_its_doc() {
        let ir = r#"ir 1;
interface Stream { read(): str; }
@deprecated("Use `Stream`.") enum OldBody { Stream(Stream); Str(str); }
@deprecated namespace Gone { interface Thing { get a(): f64; } }
enum Either { Thing(Gone.Thing); Str(str); }
old(): OldBody;
either(): Either;
"#;
        let out = crate::rust(ir, &GenerateOptions::new());
        has(
            &out,
            "#[doc = \" **Deprecated:** Use `Stream`.\"] #[wasm_bindgen(private, fallback)]",
        );
        // The macro's conversions of `Either` name `gone::Thing`.
        assert!(!out.contains("#[deprecated"), "{out}");
        assert!(!out.contains("allow(deprecated)"), "{out}");
    }

    #[test]
    fn a_deprecation_note_is_a_paragraph_after_the_doc() {
        let ir = r#"ir 1;
interface Stream { read(): str; }
/// A body.
@deprecated("Use `Stream`.") enum OldBody { Stream(Stream); Str(str); }
/// A level.
@deprecated enum Level: i32 { Low = 1; High = 2; }
old(): OldBody;
level(): Level;
"#;
        let out = crate::rust(ir, &GenerateOptions::new());
        has(&out, "#[doc = \" A body.\"] #[doc = \"\"] #[doc = \" **Deprecated:** Use `Stream`.\"] #[wasm_bindgen(private, fallback)]");
        has(
            &out,
            "#[doc = \" A level.\"] #[doc = \"\"] #[doc = \" **Deprecated.**\"] #[wasm_bindgen(",
        );
    }

    #[test]
    fn an_object_constructor_states_what_its_factory_and_builder_carry() {
        let ir = r#"ir 1;
interface Opts { @feature("ctor") @deprecated("Set `a`.") @js(object = { a = a }) new(a: f64); get a(): f64; set a(value: f64); get b(): f64?; set b(value: f64); }
@feature("lone") namespace Empty {}
"#;
        let (out, table) = gated(ir);
        has(&out, "#[cfg(feature = \"ctor\")] #[doc = \" Construct a new [`Opts`].\"] #[doc = \"\"] #[doc = \" *This API requires the crate feature `ctor`.*\"] #[allow(deprecated)] #[deprecated(note = \"Set `a`.\")] pub fn new(a: f64) -> Opts {");
        has(&out, "#[cfg(feature = \"ctor\")] #[doc = \" Start building a new [`Opts`].\"] #[doc = \"\"] #[doc = \" *This API requires the crate feature `ctor`.*\"] #[deprecated(note = \"Set `a`.\")] pub fn builder(a: f64) -> OptsBuilder {");
        // A feature of what has no binding is still one of the crate.
        assert_eq!(table, "[features]\nctor = []\nlone = []\n");
    }

    #[test]
    fn element_access_is_gated_and_deprecated_as_any_member_is() {
        let ir = "ir 1;\n@feature(\"kv\") class A {}\nclass C {\n\
                  @deprecated @js(index) at(i: u32): A?;\n\
                  @feature(\"x\") @js(delete) removeAt(key: str); }";
        let (out, table) = gated(ir);
        has(&out, "#[cfg(feature = \"kv\")] #[doc = \" *This API requires the crate feature `kv`.*\"] #[allow(deprecated)] #[deprecated] #[wasm_bindgen(method, indexing_getter)] pub fn at(this: &C, i: u32) -> Option<A>;");
        has(&out, "#[cfg(feature = \"x\")] #[doc = \" *This API requires the crate feature `x`.*\"] #[wasm_bindgen(method, indexing_deleter)] pub fn remove_at(this: &C, key: &str);");
        assert_eq!(table, "[features]\nkv = []\nx = []\n");
    }

    const CONSTANTS: &str = r#"ir 1;
@feature("dom") class Node {
  /// An element.
  static const ELEMENT_NODE: u16 = 1;
  @feature("text") @deprecated("Use `nodeType`.") static const TEXT_NODE: u16 = 3;
}
interface Plain { @feature("extra") static const A: u8 = 1; @deprecated static const B: u8 = 2; get n(): f64; }
@feature("gpu") namespace Usage { const MAP_READ: u32 = 1; @feature("write") @deprecated const MAP_WRITE: u32 = 2; }
@feature("meta") @deprecated("It is `4`.") const VERSION: f64 = 3;
const PLAIN: f64 = 1;
@feature("filters") enum Filter { @js("accept") Accept; static const FILTER_ACCEPT: f64 = 1; }
take(f: Filter);
"#;

    #[test]
    fn a_constant_is_gated_and_deprecated_as_any_member_is() {
        let (out, table) = gated(CONSTANTS);
        // The `impl` that holds a type's constants is there with the type.
        has(&out, "#[cfg(feature = \"dom\")] impl Node { #[doc = \" An element.\"] #[doc = \"\"] #[doc = \" *This API requires the crate feature `dom`.*\"] pub const ELEMENT_NODE: u16 = 1; #[cfg(feature = \"text\")] #[doc = \" *This API requires the crate features `dom` and `text`.*\"] #[deprecated(note = \"Use `nodeType`.\")] pub const TEXT_NODE: u16 = 3; }");
        has(&out, "impl Plain { #[cfg(feature = \"extra\")] #[doc = \" *This API requires the crate feature `extra`.*\"] pub const A: u8 = 1; #[deprecated] pub const B: u8 = 2; }");
        has(&out, "#[cfg(feature = \"gpu\")] pub mod usage { #[allow(unused_imports)] use super::*; #[doc = \" *This API requires the crate feature `gpu`.*\"] pub const MAP_READ: u32 = 1; #[cfg(feature = \"write\")] #[doc = \" *This API requires the crate features `gpu` and `write`.*\"] #[deprecated] pub const MAP_WRITE: u32 = 2; }");
        has(&out, "#[cfg(feature = \"meta\")] #[doc = \" *This API requires the crate feature `meta`.*\"] #[deprecated(note = \"It is `4`.\")] pub const VERSION: f64 = 3.0;");
        // An enum's statics are a module beside it, there with the enum.
        has(&out, "pub const VERSION: f64 = 3.0; pub const PLAIN: f64 = 1.0; #[cfg(feature = \"filters\")] pub mod filter { #[allow(unused_imports)] use super::*; #[doc = \" *This API requires the crate feature `filters`.*\"] pub const FILTER_ACCEPT: f64 = 1.0; }");
        assert_eq!(
            table,
            "[features]\ndom = []\nextra = []\nfilters = []\ngpu = []\nmeta = []\ntext = []\nwrite = []\n"
        );
        assert!(
            !out.contains(FEATURE) && !out.contains("allow(deprecated)"),
            "{out}"
        );
    }

    #[test]
    fn a_constant_is_deprecated_with_no_flag_and_gated_with_it_alone() {
        let out = crate::rust(CONSTANTS, &GenerateOptions::new());
        has(&out, "impl Node { #[doc = \" An element.\"] pub const ELEMENT_NODE: u16 = 1; #[deprecated(note = \"Use `nodeType`.\")] pub const TEXT_NODE: u16 = 3; }");
        has(
            &out,
            "pub const MAP_READ: u32 = 1; #[deprecated] pub const MAP_WRITE: u32 = 2;",
        );
        has(
            &out,
            "#[deprecated(note = \"It is `4`.\")] pub const VERSION: f64 = 3.0;",
        );
        assert!(!out.contains("cfg") && !out.contains(FEATURE), "{out}");
    }

    #[test]
    fn a_feature_only_an_enums_static_states_is_in_the_table() {
        let (rust, table) = gated(
            "ir 1;\nenum Filter { @js(\"accept\") Accept; \
             @feature(\"levels\") static const FILTER_ACCEPT: f64 = 1; \
             @feature(\"calls\") static of(): Filter; }\ntake(f: Filter);",
        );
        has(
            &rust,
            "#[cfg(feature = \"levels\")] #[doc = \" *This API requires the crate feature `levels`.*\"] pub const FILTER_ACCEPT: f64 = 1.0;",
        );
        assert_eq!(table, "[features]\ncalls = []\nlevels = []\n");
    }

    #[test]
    fn an_iterable_calls_no_method_of_its_own_but_its_iterator() {
        // What the `impl` calls on an iterator and its results is `js_sys`'s.
        let methods = ["next", "value", "done", "then", "scan", "unwrap_or_else"];
        let members: String = (methods.iter())
            .map(|m| format!("@feature(\"f_{m}\") {m}(): str;\n"))
            .collect();
        for result in ["str", "Tuple<str, f64>"] {
            let ir = format!(
                "ir 1;\nwith std;\nclass Cursor {{\n@js(symbol = iterator) iterator(): Iterator<{result}>;\n{members}@feature(\"f_into_tuple\") @js(name = \"intoTuple\") into_tuple(): str;\n}}"
            );
            let (out, _) = gated(&ir);
            has(
                &out,
                "} impl<'a> ::core::iter::IntoIterator for &'a Cursor {",
            );
        }
        // Its iterator's own gate is the `impl`'s.
        let ir = "ir 1;\nwith std;\nclass Cursor { @feature(\"it\") @js(symbol = iterator) iterator(): Iterator<str>; }";
        let (out, _) = gated(ir);
        has(
            &out,
            "#[cfg(feature = \"it\")] impl<'a> ::core::iter::IntoIterator for &'a Cursor {",
        );
    }

    #[test]
    fn an_entry_of_the_macros_attribute_ends_at_a_comma_outside_its_arguments() {
        let ir = "ir 1;\n@feature(\"it\") class Item {}\nclass Bag<K, V> { get(key: K): V; }\n\
                  class Items<V> extends Bag<Str, V> {}\nclass Named extends Items<Item> {}";
        let (out, _) = gated(ir);
        has(&out, "#[cfg(feature = \"it\")] #[wasm_bindgen] extern \"C\" { #[doc = \" *This API requires the crate feature `it`.*\"] # [wasm_bindgen (extends = Items , extends = Bag < JsString , Item > , extends = Object)]");
        let scan = Scan::item(&syn::parse_quote! {
            #[wasm_bindgen(extends = P::<A, fn(B, C) -> D>, extends = Q<[E; 2], F>, method, js_name = "a,b")]
            pub fn name() {}
        });
        let paths: Vec<String> = scan.paths.iter().map(|p| p.segments.join("::")).collect();
        assert_eq!(paths, ["P", "A", "B", "C", "D", "Q", "E", "F"]);
        assert_eq!(scan.extends, [["P"], ["Q"]]);
        assert_eq!(scan.flags, ["method"]);
    }

    #[test]
    fn a_scan_reads_paths_calls_and_the_values_of_the_macros_attribute() {
        let scan = Scan::item(&syn::parse_quote! {
            #[doc = "Foo"]
            #[wasm_bindgen(method, extends = a::Parent, static_method_of = Owner, js_name = "x")]
            pub fn name<'a>(this: &'a Thing, n: super::Other<Inner>, e: ::web_sys::Blob) -> Result<Made, JsValue> {
                let out = Self::__name(n).field.call::<T>(helper(Enum::Arm));
                this.run();
                self.inner.set(Thing { field: e });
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
                "T",
                "helper",
                "Enum::Arm",
                "Thing",
                "Made",
                "x"
            ]
        );
        let called = scan.paths.iter().filter(|p| p.call);
        let called: Vec<String> = called.map(|p| p.segments.join("::")).collect();
        assert_eq!(called, ["Self::__name", "helper"]);
        let methods: Vec<String> = scan
            .methods
            .iter()
            .map(|(m, on)| format!("{m}: {on:?}"))
            .collect();
        assert_eq!(
            methods,
            [
                "call: Any",
                "run: Types([Named { segments: [\"Thing\"], call: false, value: false }])",
                "set: Field(\"inner\")"
            ]
        );
        assert_eq!(scan.extends, [["a", "Parent"]]);
        assert_eq!(scan.static_of, Some(vec!["Owner".to_string()]));
        assert_eq!(scan.flags, ["method"]);
    }
}
