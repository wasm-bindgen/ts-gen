//! The arrow from the Rust to its gates: with `--cargo-features`, the
//! output compiles under any set of the features it is gated on
//! (CONVENTIONS.md, "Features").
//!
//! `rust-gates` reads the gated Rust as `rustc` does under a set of
//! features, with `syn` and nothing of the generator's pass: the items a
//! `#[cfg]` leaves, what each of them names, the private ones that none
//! of them names, and the public ones whose doc requires other features
//! than their gates do. A name is resolved as it is written, from the
//! module it is in, so a variant, a field, a local or a type parameter
//! spelled as a type is none. A method is one of the type it is called
//! on where the call says which: `self`, a field of `self`, a local of a
//! stated type. Elsewhere it is read by its name alone, which says what
//! may use a private item and never that a name is left out.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use proc_macro2::{Delimiter, TokenStream, TokenTree};
use quote::ToTokens;
use syn::punctuated::Punctuated;
use syn::visit::{self, Visit};
use syn::{Attribute, Expr, ForeignItem, ImplItem, Item, Meta, Token};
use ts_gen_abi::ir::{Decl, Ir, Member, MemberKind};

use crate::gen::dts::{self, For};
use crate::oracle::front::{config, dump, generate_from, handed};
use crate::{stage, Failure, Oracle, Source};

pub const GATES: Oracle = Oracle {
    name: "rust-gates",
    about: "a `.d.ts` that states features generates Rust that, under any set of them, names nothing its gates leave out and leaves no private item unused, with each constant gated and deprecated as the IR states it",
    check: rust_gates,
    cost: 160,
};

/// What is wrong, and where: the first is a failure's kind.
type Finding = (String, String);

/// A `#[cfg(..)]`, as the gates write one.
enum Cfg {
    Feature(String),
    All(Vec<Cfg>),
    Any(Vec<Cfg>),
}

impl Cfg {
    fn of(meta: &Meta) -> Result<Cfg, String> {
        let unread = || format!("`{}`", meta.to_token_stream());
        match meta {
            Meta::NameValue(nv) if nv.path.is_ident("feature") => match &nv.value {
                Expr::Lit(syn::ExprLit {
                    lit: syn::Lit::Str(name),
                    ..
                }) => Ok(Cfg::Feature(name.value())),
                _ => Err(unread()),
            },
            Meta::List(list) if list.path.is_ident("all") || list.path.is_ident("any") => {
                let inner = Punctuated::<Meta, Token![,]>::parse_terminated;
                let inner = list.parse_args_with(inner).map_err(|_| unread())?;
                let inner = inner.iter().map(Cfg::of).collect::<Result<_, _>>()?;
                Ok(match list.path.is_ident("all") {
                    true => Cfg::All(inner),
                    false => Cfg::Any(inner),
                })
            }
            _ => Err(unread()),
        }
    }

    fn holds(&self, on: &BTreeSet<&str>) -> bool {
        match self {
            Cfg::Feature(f) => on.contains(f.as_str()),
            Cfg::All(all) => all.iter().all(|c| c.holds(on)),
            Cfg::Any(any) => any.iter().any(|c| c.holds(on)),
        }
    }

    fn features<'c>(&'c self, out: &mut BTreeSet<&'c str>) {
        match self {
            Cfg::Feature(f) => drop(out.insert(f)),
            Cfg::All(inner) | Cfg::Any(inner) => inner.iter().for_each(|c| c.features(out)),
        }
    }
}

impl std::fmt::Display for Cfg {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let list = |inner: &[Cfg]| {
            let inner: Vec<String> = inner.iter().map(Cfg::to_string).collect();
            inner.join(", ")
        };
        match self {
            Cfg::Feature(name) => write!(f, "feature = {name:?}"),
            Cfg::All(inner) => write!(f, "all({})", list(inner)),
            Cfg::Any(inner) => write!(f, "any({})", list(inner)),
        }
    }
}

fn is_cfg(a: &Attribute) -> bool {
    a.path().is_ident("cfg")
}

/// The gates of `attrs`.
fn cfgs(attrs: &[Attribute]) -> Result<Vec<Cfg>, String> {
    let read = |a: &Attribute| match a.parse_args::<Meta>() {
        Ok(meta) => Cfg::of(&meta),
        Err(_) => Err(format!("`{}`", a.to_token_stream())),
    };
    attrs.iter().filter(|a| is_cfg(a)).map(read).collect()
}

/// A token stream as it is read, without the spaces between its tokens
/// that a path, a call and a reference have none of.
fn spell(tokens: impl ToTokens) -> String {
    let mut out = tokens.to_token_stream().to_string();
    for (spaced, read) in [
        (" :: ", "::"),
        (" (", "("),
        (" : ", ": "),
        ("& ", "&"),
        (" ,", ","),
        (" <", "<"),
        ("< ", "<"),
        (" >", ">"),
        (" ;", ";"),
    ] {
        out = out.replace(spaced, read);
    }
    out
}

/// One item of the output, in the file's order: a module, a block of
/// imports and an `impl` are before what they hold.
struct Node {
    parent: Option<usize>,
    cfg: Vec<Cfg>,
    /// What a failure calls it.
    label: String,
    /// Not `pub`, and no item of a trait's `impl`: one `rustc` warns of
    /// where nothing uses it.
    private: bool,
    /// Under `#[allow(dead_code)]`, its own or that of what it is in.
    allowed: bool,
    /// The features the doc of a `pub` item says it requires.
    requires: Option<BTreeSet<String>>,
    names: Vec<Named>,
}

/// A name an item writes, with the items that declare it where the item
/// reads it.
struct Named {
    name: String,
    what: &'static str,
    declared: Vec<usize>,
    /// It is the name as `rustc` resolves it, which needs one of
    /// `declared`. Else it is a method read by its name alone.
    resolved: bool,
}

/// The item a name is read in.
#[derive(Default)]
struct Cx {
    module: usize,
    generics: HashSet<String>,
    /// The type its `impl` is of.
    own: Option<Vec<usize>>,
}

/// How many imports a name is read through, at most.
const IMPORTED: u8 = 16;

enum Found {
    Module(usize),
    Types(Vec<usize>),
    No,
}

/// Where a path leads.
#[derive(Default)]
struct Walk {
    modules: Vec<usize>,
    /// The types its first segment that is one names, and that
    /// segment's place.
    types: Option<(Vec<usize>, usize)>,
    /// The module it names, where each segment is one.
    ends: Option<usize>,
}

/// A module, with its parent and its item: the file has neither.
#[derive(Default)]
struct Module {
    parent: Option<usize>,
    node: Option<usize>,
    name: String,
}

/// What an import brings into a module: one name, or all of a module's.
struct Import {
    name: Option<String>,
    path: Vec<String>,
}

#[derive(Default)]
struct Model {
    nodes: Vec<Node>,
    /// The file, and then each module.
    modules: Vec<Module>,
    inner: HashMap<(usize, String), usize>,
    imports: Vec<Vec<Import>>,
    /// The types a module declares, by name.
    types: HashMap<(usize, String), Vec<usize>>,
    /// The functions a module declares, by name.
    functions: HashMap<(usize, String), Vec<usize>>,
    /// The functions of types, by name, each with the types it is of.
    methods: HashMap<String, Vec<(usize, Vec<usize>)>>,
    /// The types of a struct's fields.
    fields: HashMap<(usize, String), Vec<usize>>,
}

/// What is read of an item once every declaration is known.
enum Syntax<'a> {
    Item(&'a Item),
    Foreign(&'a ForeignItem),
    Member(&'a ImplItem),
    /// An `impl`, without its items.
    Impl,
}

struct Pending<'a> {
    node: usize,
    module: usize,
    within: Option<&'a syn::ItemImpl>,
    syntax: Syntax<'a>,
}

/// A function to declare: under its module where `of` is none, else as
/// one of the type at that path.
struct Function {
    node: usize,
    module: usize,
    name: String,
    of: Option<Vec<String>>,
}

#[derive(Default)]
struct Collect<'a> {
    model: Model,
    pending: Vec<Pending<'a>>,
    functions: Vec<Function>,
    fields: Vec<(usize, usize, String, Vec<String>)>,
}

/// A line of a doc.
fn doc(a: &Attribute) -> Option<String> {
    match &a.meta {
        Meta::NameValue(nv) if nv.path.is_ident("doc") => match &nv.value {
            Expr::Lit(syn::ExprLit {
                lit: syn::Lit::Str(line),
                ..
            }) => Some(line.value()),
            _ => None,
        },
        _ => None,
    }
}

/// Whether a doc's line is the one the gates add, which says the
/// features an item requires, each in backticks.
fn requires(line: &str) -> bool {
    line.starts_with(" *This API requires the crate feature") && line.ends_with(".*")
}

/// `#[allow(dead_code)]`, or `unused`.
fn allows_dead(attrs: &[Attribute]) -> bool {
    let allows = |a: &Attribute| {
        let lints = Punctuated::<syn::Path, Token![,]>::parse_terminated;
        let lints = a.parse_args_with(lints).unwrap_or_default();
        let dead = |l: &syn::Path| l.is_ident("dead_code") || l.is_ident("unused");
        a.path().is_ident("allow") && lints.iter().any(dead)
    };
    attrs.iter().any(allows)
}

/// The path of the type a value of `ty` is of: `Sum` of `&Sum`.
fn head(ty: &syn::Type) -> Option<Vec<String>> {
    match ty {
        syn::Type::Reference(r) => head(&r.elem),
        syn::Type::Paren(p) => head(&p.elem),
        syn::Type::Group(g) => head(&g.elem),
        syn::Type::Path(p) if p.qself.is_none() && p.path.leading_colon.is_none() => Some(
            p.path
                .segments
                .iter()
                .map(|s| s.ident.to_string())
                .collect(),
        ),
        _ => None,
    }
}

/// The path of the type a constructor makes: `T` of `Result<T, E>` too.
fn made(output: &syn::ReturnType) -> Option<Vec<String>> {
    let syn::ReturnType::Type(_, ty) = output else {
        return None;
    };
    let syn::Type::Path(p) = &**ty else {
        return head(ty);
    };
    let last = p.path.segments.last()?;
    match &last.arguments {
        syn::PathArguments::AngleBracketed(args) if last.ident == "Result" => {
            args.args.iter().find_map(|arg| match arg {
                syn::GenericArgument::Type(ok) => head(ok),
                _ => None,
            })
        }
        _ => head(ty),
    }
}

/// The entries of `#[wasm_bindgen(..)]`: each key with the tokens of its
/// value, none for a flag.
fn entries(attrs: &[Attribute]) -> Vec<(String, Vec<TokenTree>)> {
    let mut out = Vec::new();
    for a in attrs.iter().filter(|a| a.path().is_ident("wasm_bindgen")) {
        let Meta::List(list) = &a.meta else {
            continue;
        };
        let tokens: Vec<TokenTree> = list.tokens.clone().into_iter().collect();
        let is = |t: &TokenTree, c: char| matches!(t, TokenTree::Punct(p) if p.as_char() == c);
        let mut at = 0;
        while at < tokens.len() {
            let key = match &tokens[at] {
                TokenTree::Ident(key) => key.to_string(),
                _ => String::new(),
            };
            // A type's arguments have commas that don't end its entry.
            let typed = matches!(key.as_str(), "extends" | "static_method_of");
            let (start, mut depth) = (at, 0);
            while at < tokens.len() && !(depth == 0 && is(&tokens[at], ',')) {
                depth += i32::from(typed && is(&tokens[at], '<'));
                depth -= i32::from(typed && is(&tokens[at], '>'));
                at += 1;
            }
            let entry = &tokens[start..at];
            at += 1;
            match entry {
                [_] => out.push((key, Vec::new())),
                [_, eq, value @ ..] if is(eq, '=') => out.push((key, value.to_vec())),
                _ => {}
            }
        }
    }
    out
}

/// The type an import is a function of, as its attribute says: a
/// method's receiver, a static's class, what a constructor makes. None
/// for a function of its module, and no segment where the type isn't a
/// path.
fn imported_of(f: &syn::ForeignItemFn) -> Option<Vec<String>> {
    let entries = entries(&f.attrs);
    let flag = |name: &str| entries.iter().any(|(key, _)| key == name);
    let of = entries.iter().find(|(key, _)| key == "static_method_of");
    if let Some((_, class)) = of {
        let class = syn::parse2::<syn::Type>(class.iter().cloned().collect());
        return Some(class.ok().and_then(|c| head(&c)).unwrap_or_default());
    }
    if flag("method") {
        let this = f.sig.inputs.first().and_then(|this| match this {
            syn::FnArg::Typed(this) => head(&this.ty),
            syn::FnArg::Receiver(_) => None,
        });
        return Some(this.unwrap_or_default());
    }
    flag("constructor").then(|| made(&f.sig.output).unwrap_or_default())
}

/// The names `use tree` brings in, each with its path.
fn imports(tree: &syn::UseTree, path: &mut Vec<String>, out: &mut Vec<Import>) {
    match tree {
        syn::UseTree::Path(p) => {
            path.push(p.ident.to_string());
            imports(&p.tree, path, out);
            path.pop();
        }
        syn::UseTree::Name(n) => {
            let mut path = path.clone();
            path.push(n.ident.to_string());
            out.push(Import {
                name: Some(n.ident.to_string()),
                path,
            });
        }
        syn::UseTree::Rename(r) => {
            let mut path = path.clone();
            path.push(r.ident.to_string());
            out.push(Import {
                name: Some(r.rename.to_string()),
                path,
            });
        }
        syn::UseTree::Glob(_) => out.push(Import {
            name: None,
            path: path.clone(),
        }),
        syn::UseTree::Group(g) => g.items.iter().for_each(|t| imports(t, path, out)),
    }
}

impl<'a> Collect<'a> {
    fn node(
        &mut self,
        parent: Option<usize>,
        attrs: &[Attribute],
        label: String,
        private: bool,
    ) -> Result<usize, Finding> {
        let unread = "a gate isn't one the oracle reads".to_string();
        let cfg = cfgs(attrs).map_err(|cfg| (unread, format!("{cfg}, on `{label}`")))?;
        let outer = parent.is_some_and(|p| self.model.nodes[p].allowed);
        self.model.nodes.push(Node {
            parent,
            cfg,
            label,
            private,
            allowed: outer || allows_dead(attrs),
            requires: None,
            names: Vec::new(),
        });
        Ok(self.model.nodes.len() - 1)
    }

    /// An item that isn't one of others, by its visibility.
    fn leaf(
        &mut self,
        parent: Option<usize>,
        attrs: &[Attribute],
        label: String,
        vis: Option<&syn::Visibility>,
    ) -> Result<usize, Finding> {
        let private = vis.is_some_and(|vis| matches!(vis, syn::Visibility::Inherited));
        let node = self.node(parent, attrs, label, private)?;
        if vis.is_some_and(|vis| matches!(vis, syn::Visibility::Public(_))) {
            let lines = attrs.iter().filter_map(doc).filter(|line| requires(line));
            let names = lines.flat_map(|line| {
                let quoted = line.split('`').skip(1).step_by(2);
                quoted.map(str::to_string).collect::<Vec<_>>()
            });
            self.model.nodes[node].requires = Some(names.collect());
        }
        Ok(node)
    }

    /// Leaves `syntax` to be read once every declaration is collected.
    fn read(
        &mut self,
        node: usize,
        module: usize,
        within: Option<&'a syn::ItemImpl>,
        syntax: Syntax<'a>,
    ) {
        self.pending.push(Pending {
            node,
            module,
            within,
            syntax,
        });
    }

    /// Where a failure says an item of `module` is.
    fn within(&self, module: usize) -> String {
        let outer = std::iter::successors(Some(module), |at| self.model.modules[*at].parent);
        let mut names: Vec<&str> = outer
            .map(|at| self.model.modules[at].name.as_str())
            .collect();
        names.pop();
        names.reverse();
        match names.is_empty() {
            true => String::new(),
            false => format!(", in mod {}", names.join("::")),
        }
    }

    fn items(
        &mut self,
        items: &'a [Item],
        module: usize,
        parent: Option<usize>,
    ) -> Result<(), Finding> {
        for item in items {
            let at = self.within(module);
            match item {
                Item::Mod(m) => {
                    let label = format!("mod {}{at}", m.ident);
                    let node = self.node(parent, &m.attrs, label, false)?;
                    let inner = self.model.modules.len();
                    self.model.modules.push(Module {
                        parent: Some(module),
                        node: Some(node),
                        name: m.ident.to_string(),
                    });
                    self.model.imports.push(Vec::new());
                    self.model
                        .inner
                        .insert((module, m.ident.to_string()), inner);
                    if let Some((_, items)) = &m.content {
                        self.items(items, inner, Some(node))?;
                    }
                }
                Item::ForeignMod(block) => {
                    let label = format!("extern \"C\"{at}");
                    let node = self.node(parent, &block.attrs, label, false)?;
                    for item in &block.items {
                        self.foreign(item, module, node, &at)?;
                    }
                }
                Item::Impl(i) => {
                    let of = spell(&i.self_ty);
                    let label = match &i.trait_ {
                        Some((_, path, _)) => format!("impl {} for {of}{at}", spell(path)),
                        None => format!("impl {of}{at}"),
                    };
                    let node = self.node(parent, &i.attrs, label.clone(), false)?;
                    self.read(node, module, Some(i), Syntax::Impl);
                    for member in &i.items {
                        self.member(member, i, module, node, &label)?;
                    }
                }
                Item::Use(u) => {
                    let node = self.node(parent, &u.attrs, format!("{}{at}", spell(u)), false)?;
                    imports(&u.tree, &mut Vec::new(), &mut self.model.imports[module]);
                    self.read(node, module, None, Syntax::Item(item));
                }
                item => self.item(item, module, parent, &at)?,
            }
        }
        Ok(())
    }

    /// An item that holds no other.
    fn item(
        &mut self,
        item: &'a Item,
        module: usize,
        parent: Option<usize>,
        at: &str,
    ) -> Result<(), Finding> {
        let none: &[Attribute] = &[];
        let (attrs, vis, kind, name) = match item {
            Item::Struct(i) => (&i.attrs[..], Some(&i.vis), "struct", Some(&i.ident)),
            Item::Enum(i) => (&i.attrs[..], Some(&i.vis), "enum", Some(&i.ident)),
            Item::Union(i) => (&i.attrs[..], Some(&i.vis), "union", Some(&i.ident)),
            Item::Type(i) => (&i.attrs[..], Some(&i.vis), "type", Some(&i.ident)),
            Item::Trait(i) => (&i.attrs[..], Some(&i.vis), "trait", Some(&i.ident)),
            Item::Fn(i) => (&i.attrs[..], Some(&i.vis), "fn", Some(&i.sig.ident)),
            Item::Const(i) => (&i.attrs[..], Some(&i.vis), "const", Some(&i.ident)),
            Item::Static(i) => (&i.attrs[..], Some(&i.vis), "static", Some(&i.ident)),
            Item::Macro(i) => (&i.attrs[..], None, "macro", None),
            _ => (none, None, "item", None),
        };
        let name = name.map(|n| n.to_string()).unwrap_or_default();
        let node = self.leaf(parent, attrs, format!("{kind} {name}{at}"), vis)?;
        if let Item::Struct(s) = item {
            for field in &s.fields {
                if let (Some(name), Some(ty)) = (&field.ident, head(&field.ty)) {
                    self.fields.push((node, module, name.to_string(), ty));
                }
            }
        }
        match item {
            Item::Fn(_) => self.functions.push(Function {
                node,
                module,
                name,
                of: None,
            }),
            Item::Struct(_) | Item::Enum(_) | Item::Union(_) | Item::Type(_) | Item::Trait(_) => {
                let named = (module, name);
                self.model.types.entry(named).or_default().push(node);
            }
            _ => {}
        }
        self.read(node, module, None, Syntax::Item(item));
        Ok(())
    }

    fn foreign(
        &mut self,
        item: &'a ForeignItem,
        module: usize,
        parent: usize,
        at: &str,
    ) -> Result<(), Finding> {
        let node = match item {
            ForeignItem::Type(t) => {
                let label = format!("type {}{at}", t.ident);
                let node = self.leaf(Some(parent), &t.attrs, label, Some(&t.vis))?;
                let name = (module, t.ident.to_string());
                self.model.types.entry(name).or_default().push(node);
                node
            }
            ForeignItem::Fn(f) => {
                let label = format!("{}{at}", spell(&f.sig));
                let node = self.leaf(Some(parent), &f.attrs, label, Some(&f.vis))?;
                self.functions.push(Function {
                    node,
                    module,
                    name: f.sig.ident.to_string(),
                    of: imported_of(f),
                });
                node
            }
            ForeignItem::Static(s) => {
                let label = format!("static {}{at}", s.ident);
                self.leaf(Some(parent), &s.attrs, label, Some(&s.vis))?
            }
            other => self.node(Some(parent), &[], spell(other), false)?,
        };
        self.read(node, module, None, Syntax::Foreign(item));
        Ok(())
    }

    fn member(
        &mut self,
        item: &'a ImplItem,
        within: &'a syn::ItemImpl,
        module: usize,
        parent: usize,
        of: &str,
    ) -> Result<(), Finding> {
        let inherent = within.trait_.is_none();
        let node = match item {
            ImplItem::Fn(f) => {
                let label = format!("{}, in {of}", spell(&f.sig));
                // An item of a trait's `impl` is as public as the trait.
                let vis = inherent.then_some(&f.vis);
                let node = self.leaf(Some(parent), &f.attrs, label, vis)?;
                if inherent {
                    self.functions.push(Function {
                        node,
                        module,
                        name: f.sig.ident.to_string(),
                        of: Some(head(&within.self_ty).unwrap_or_default()),
                    });
                }
                node
            }
            ImplItem::Type(t) => {
                let label = format!("type {}, in {of}", t.ident);
                self.node(Some(parent), &t.attrs, label, false)?
            }
            ImplItem::Const(c) => {
                let label = format!("const {}, in {of}", c.ident);
                self.leaf(Some(parent), &c.attrs, label, inherent.then_some(&c.vis))?
            }
            other => self.node(
                Some(parent),
                &[],
                format!("{}, in {of}", spell(other)),
                false,
            )?,
        };
        self.read(node, module, Some(within), Syntax::Member(item));
        Ok(())
    }
}

/// What a method is called on.
enum On {
    Own,
    Field(String),
    Local(String),
    Other,
}

fn on(e: &Expr) -> On {
    match e {
        Expr::Paren(e) => on(&e.expr),
        Expr::Group(e) => on(&e.expr),
        Expr::Reference(e) => on(&e.expr),
        Expr::Unary(e) if matches!(e.op, syn::UnOp::Deref(_)) => on(&e.expr),
        Expr::Path(e) if e.path.is_ident("self") => On::Own,
        Expr::Path(e) => match e.path.get_ident() {
            Some(local) => On::Local(local.to_string()),
            None => On::Other,
        },
        Expr::Field(e) => match (&*e.base, &e.member) {
            (Expr::Path(base), syn::Member::Named(field)) if base.path.is_ident("self") => {
                On::Field(field.to_string())
            }
            _ => On::Other,
        },
        _ => On::Other,
    }
}

/// The words TypeScript has for a type, which name no class in a test.
const WORDS: &[&str] = &[
    "string",
    "number",
    "boolean",
    "bigint",
    "any",
    "unknown",
    "symbol",
    "object",
    "function",
    "undefined",
    "never",
    "void",
    "null",
    "true",
    "false",
];

fn is_punct(t: &TokenTree, c: char) -> bool {
    matches!(t, TokenTree::Punct(p) if p.as_char() == c)
}

/// The paths among `tokens`, those of another crate (`::path`) aside.
fn paths(tokens: &[TokenTree]) -> Vec<Vec<String>> {
    let ident = |at: usize| match tokens.get(at) {
        Some(TokenTree::Ident(id)) => Some(id.to_string()),
        _ => None,
    };
    let colons = |at: usize| {
        let colon = |at: usize| tokens.get(at).is_some_and(|t| is_punct(t, ':'));
        colon(at) && colon(at + 1)
    };
    let mut out = Vec::new();
    let mut at = 0;
    while at < tokens.len() {
        let other = colons(at);
        at += if other { 2 } else { 0 };
        let Some(first) = ident(at) else {
            at += 1;
            continue;
        };
        let mut path = vec![first];
        at += 1;
        while let (true, Some(next)) = (colons(at), ident(at + 2)) {
            path.push(next);
            at += 3;
        }
        if !other {
            out.push(path);
        }
    }
    out
}

/// What an item writes, before any of it is resolved.
#[derive(Default)]
struct Scan {
    generics: HashSet<String>,
    /// Each path, and whether its last segment is a value.
    paths: Vec<(Vec<String>, bool)>,
    calls: Vec<(String, On)>,
    /// Each local, with the path of its type where it is bound once and
    /// its type is stated.
    locals: HashMap<String, Option<Vec<String>>>,
    /// The words of a macro's arguments, which have no syntax.
    words: Vec<String>,
}

impl Scan {
    fn path(&mut self, path: &syn::Path, value: bool) {
        if path.leading_colon.is_none() {
            let segments = path.segments.iter().map(|s| s.ident.to_string());
            self.paths.push((segments.collect(), value));
        }
    }

    fn bind(&mut self, name: String, ty: Option<Vec<String>>) {
        let again = self.locals.contains_key(&name);
        self.locals.insert(name, ty.filter(|_| !again));
    }

    fn params(&mut self, generics: &syn::Generics) {
        for p in &generics.params {
            match p {
                syn::GenericParam::Type(t) => drop(self.generics.insert(t.ident.to_string())),
                syn::GenericParam::Const(c) => drop(self.generics.insert(c.ident.to_string())),
                syn::GenericParam::Lifetime(_) => {}
            }
        }
    }

    /// A type test (CONVENTIONS.md, "Shapes have no runtime class"): a
    /// path alone is a Rust function, and one among `&`, `|` and object
    /// types is a class.
    fn test(&mut self, tokens: &[TokenTree]) {
        let joined = |t: &TokenTree| {
            matches!(t, TokenTree::Group(_)) || is_punct(t, '&') || is_punct(t, '|')
        };
        let alone = !tokens.iter().any(joined);
        for path in paths(tokens) {
            self.paths.push((path, alone));
        }
        self.objects(tokens);
    }

    /// The classes the properties of each object type of `tokens` are
    /// typed by: what follows a property's `:`.
    fn objects(&mut self, tokens: &[TokenTree]) {
        for t in tokens {
            let TokenTree::Group(object) = t else {
                continue;
            };
            if object.delimiter() != Delimiter::Brace {
                continue;
            }
            let inner: Vec<TokenTree> = object.stream().into_iter().collect();
            for property in inner.split(|t| is_punct(t, ',')) {
                let [_, colon, ty @ ..] = property else {
                    continue;
                };
                if !is_punct(colon, ':') {
                    continue;
                }
                for path in paths(ty) {
                    if !matches!(path.as_slice(), [word] if WORDS.contains(&word.as_str())) {
                        self.paths.push((path, false));
                    }
                }
                self.objects(ty);
            }
        }
    }

    fn words(&mut self, tokens: TokenStream) {
        for t in tokens {
            match t {
                TokenTree::Ident(word) => self.words.push(word.to_string()),
                TokenTree::Group(inner) => self.words(inner.stream()),
                _ => {}
            }
        }
    }
}

impl<'ast> Visit<'ast> for Scan {
    fn visit_generics(&mut self, g: &'ast syn::Generics) {
        self.params(g);
        visit::visit_generics(self, g);
    }

    fn visit_type_path(&mut self, t: &'ast syn::TypePath) {
        self.path(&t.path, false);
        visit::visit_type_path(self, t);
    }

    fn visit_expr_path(&mut self, e: &'ast syn::ExprPath) {
        self.path(&e.path, true);
        visit::visit_expr_path(self, e);
    }

    fn visit_expr_struct(&mut self, e: &'ast syn::ExprStruct) {
        self.path(&e.path, false);
        visit::visit_expr_struct(self, e);
    }

    fn visit_pat_struct(&mut self, p: &'ast syn::PatStruct) {
        self.path(&p.path, false);
        visit::visit_pat_struct(self, p);
    }

    fn visit_pat_tuple_struct(&mut self, p: &'ast syn::PatTupleStruct) {
        self.path(&p.path, true);
        visit::visit_pat_tuple_struct(self, p);
    }

    fn visit_trait_bound(&mut self, b: &'ast syn::TraitBound) {
        self.path(&b.path, false);
        visit::visit_trait_bound(self, b);
    }

    fn visit_expr_method_call(&mut self, c: &'ast syn::ExprMethodCall) {
        self.calls.push((c.method.to_string(), on(&c.receiver)));
        visit::visit_expr_method_call(self, c);
    }

    fn visit_pat_ident(&mut self, p: &'ast syn::PatIdent) {
        self.bind(p.ident.to_string(), None);
        visit::visit_pat_ident(self, p);
    }

    fn visit_pat_type(&mut self, p: &'ast syn::PatType) {
        match &*p.pat {
            syn::Pat::Ident(local) if local.subpat.is_none() => {
                self.bind(local.ident.to_string(), head(&p.ty));
                self.visit_type(&p.ty);
            }
            _ => visit::visit_pat_type(self, p),
        }
    }

    fn visit_item_use(&mut self, u: &'ast syn::ItemUse) {
        let mut brought = Vec::new();
        imports(&u.tree, &mut Vec::new(), &mut brought);
        let paths = brought.into_iter().filter(|_| u.leading_colon.is_none());
        self.paths.extend(paths.map(|i| (i.path, false)));
    }

    fn visit_attribute(&mut self, a: &'ast Attribute) {
        for (key, value) in entries(std::slice::from_ref(a)) {
            match key.as_str() {
                "extends" | "static_method_of" => {
                    if let Ok(ty) = syn::parse2::<syn::Type>(value.into_iter().collect()) {
                        self.visit_type(&ty);
                    }
                }
                "is_type_of" => self.test(&value),
                _ => {}
            }
        }
    }

    fn visit_macro(&mut self, m: &'ast syn::Macro) {
        self.words(m.tokens.clone());
        let args = Punctuated::<Expr, Token![,]>::parse_terminated;
        if let Ok(args) = m.parse_body_with(args) {
            args.iter().for_each(|arg| self.visit_expr(arg));
        }
    }
}

impl Model {
    fn of(file: &syn::File) -> Result<Model, Finding> {
        let mut collect = Collect::default();
        collect.model.modules.push(Module::default());
        collect.model.imports.push(Vec::new());
        collect.items(&file.items, 0, None)?;
        let Collect {
            mut model,
            pending,
            functions,
            fields,
        } = collect;
        for (node, module, field, ty) in fields {
            let cx = Cx {
                module,
                ..Default::default()
            };
            if let Some(types) = model.ends_in(&ty, &cx) {
                model.fields.insert((node, field), types);
            }
        }
        for f in functions {
            let cx = Cx {
                module: f.module,
                ..Default::default()
            };
            match f.of {
                Some(of) => {
                    let of = model.ends_in(&of, &cx).unwrap_or_default();
                    model.methods.entry(f.name).or_default().push((f.node, of));
                }
                None => {
                    let named = (f.module, f.name);
                    model.functions.entry(named).or_default().push(f.node);
                }
            }
        }
        for p in pending {
            let mut scan = Scan::default();
            let mut cx = Cx {
                module: p.module,
                ..Default::default()
            };
            if let Some(i) = p.within {
                scan.params(&i.generics);
                cx.generics = scan.generics.clone();
                cx.own = head(&i.self_ty).and_then(|of| model.ends_in(&of, &cx));
            }
            match (p.syntax, p.within) {
                (Syntax::Item(item), _) => scan.visit_item(item),
                (Syntax::Foreign(item), _) => scan.visit_foreign_item(item),
                (Syntax::Member(item), _) => scan.visit_impl_item(item),
                (Syntax::Impl, Some(i)) => {
                    scan.visit_generics(&i.generics);
                    if let Some((_, of, _)) = &i.trait_ {
                        scan.path(of, false);
                        scan.visit_path(of);
                    }
                    scan.visit_type(&i.self_ty);
                }
                (Syntax::Impl, None) => {}
            }
            cx.generics = scan.generics.clone();
            model.nodes[p.node].names = model.named(&scan, &cx);
        }
        Ok(model)
    }

    /// What `name` is where `module` reads it: declared there, imported
    /// by name, or by an import of all a module has. An import's own
    /// path is read through no import, and `depth` ends a circle of
    /// them.
    fn find(&self, module: usize, name: &str, depth: u8) -> Found {
        let named = (module, name.to_string());
        if let Some(inner) = self.inner.get(&named) {
            return Found::Module(*inner);
        }
        if let Some(types) = self.types.get(&named) {
            return Found::Types(types.clone());
        }
        if depth == IMPORTED {
            return Found::No;
        }
        let cx = Cx {
            module,
            ..Default::default()
        };
        let by_name = |i: &&Import| i.name.as_deref() == Some(name);
        if let Some(import) = self.imports[module].iter().find(by_name) {
            let walk = self.walk(&import.path, &cx, IMPORTED);
            return match (walk.types, walk.ends) {
                (Some((types, at)), _) if at + 1 == import.path.len() => Found::Types(types),
                (None, Some(module)) => Found::Module(module),
                _ => Found::No,
            };
        }
        for all in self.imports[module].iter().filter(|i| i.name.is_none()) {
            let Some(of) = self.walk(&all.path, &cx, IMPORTED).ends else {
                continue;
            };
            match self.find(of, name, depth + 1) {
                Found::No => {}
                found => return found,
            }
        }
        Found::No
    }

    /// Follows `segments` from the module of `cx`, to the first that
    /// names a type or isn't declared here.
    fn walk(&self, segments: &[String], cx: &Cx, depth: u8) -> Walk {
        let mut out = Walk::default();
        let mut at = cx.module;
        for (i, segment) in segments.iter().enumerate() {
            match segment.as_str() {
                "self" if i == 0 => {}
                "crate" if i == 0 => at = 0,
                "super" => match self.modules[at].parent {
                    Some(parent) => at = parent,
                    None => return out,
                },
                "Self" if i == 0 => {
                    out.types = cx.own.clone().map(|own| (own, 0));
                    return out;
                }
                name if i == 0 && cx.generics.contains(name) => return out,
                name => match self.find(at, name, depth) {
                    Found::Module(inner) => {
                        out.modules.push(inner);
                        at = inner;
                    }
                    Found::Types(types) => {
                        out.types = Some((types, i));
                        return out;
                    }
                    Found::No => return out,
                },
            }
        }
        out.ends = Some(at);
        out
    }

    /// The types `path` names with its last segment.
    fn ends_in(&self, path: &[String], cx: &Cx) -> Option<Vec<usize>> {
        let (types, at) = self.walk(path, cx, 0).types?;
        (at + 1 == path.len()).then_some(types)
    }

    /// The functions `name` is where `module` calls it.
    fn function(&self, module: usize, name: &str, depth: u8) -> Vec<usize> {
        if let Some(declared) = self.functions.get(&(module, name.to_string())) {
            return declared.clone();
        }
        if depth == IMPORTED {
            return Vec::new();
        }
        let cx = Cx {
            module,
            ..Default::default()
        };
        for import in &self.imports[module] {
            let (path, last) = match &import.name {
                Some(named) if named == name => match import.path.split_last() {
                    Some((last, path)) => (path, last.as_str()),
                    None => continue,
                },
                Some(_) => continue,
                None => (&import.path[..], name),
            };
            let Some(of) = self.walk(path, &cx, IMPORTED).ends else {
                continue;
            };
            let found = match import.name {
                Some(_) => self.functions.get(&(of, last.to_string())).cloned(),
                None => Some(self.function(of, last, depth + 1)),
            };
            if let Some(found) = found.filter(|f| !f.is_empty()) {
                return found;
            }
        }
        Vec::new()
    }

    /// The functions named `name` of the types `of`, or of any type.
    fn methods(&self, name: &str, of: Option<&[usize]>) -> Vec<usize> {
        let named = self.methods.get(name).into_iter().flatten();
        let of_these = |types: &[usize]| of.is_none_or(|of| types.iter().any(|t| of.contains(t)));
        named
            .filter(|(_, types)| of_these(types))
            .map(|(f, _)| *f)
            .collect()
    }

    /// Every function and type named `name`, wherever it is declared.
    fn anywhere(&self, name: &str) -> Vec<usize> {
        let mut out = self.methods(name, None);
        let named = |declared: &HashMap<(usize, String), Vec<usize>>| -> Vec<usize> {
            let named = declared.iter().filter(|((_, n), _)| n == name);
            named.flat_map(|(_, nodes)| nodes.iter().copied()).collect()
        };
        out.extend(named(&self.functions));
        out.extend(named(&self.types));
        out.sort();
        out
    }

    /// The types a method's receiver is of, where the call says.
    fn receiver(&self, on: &On, scan: &Scan, cx: &Cx) -> Option<Vec<usize>> {
        match on {
            On::Own => cx.own.clone(),
            On::Field(field) => {
                let own = cx.own.as_ref()?;
                let of = |own: &usize| self.fields.get(&(*own, field.clone()));
                let types: Vec<usize> = own.iter().filter_map(of).flatten().copied().collect();
                (!types.is_empty()).then_some(types)
            }
            On::Local(local) => self.ends_in(scan.locals.get(local)?.as_ref()?, cx),
            On::Other => None,
        }
    }

    /// What `scan` names, each as the module of `cx` resolves it.
    fn named(&self, scan: &Scan, cx: &Cx) -> Vec<Named> {
        let mut out = Vec::new();
        let mut name = |name: &str, what, declared: Vec<usize>, resolved| {
            if !declared.is_empty() {
                out.push(Named {
                    name: name.to_string(),
                    what,
                    declared,
                    resolved,
                });
            }
        };
        for (segments, value) in &scan.paths {
            let written = segments.join("::");
            let (prefix, last) = match (value, segments.split_last()) {
                (true, Some((last, prefix))) => (prefix, Some(last.as_str())),
                _ => (&segments[..], None),
            };
            if let (Some(last), true) = (last, prefix.is_empty()) {
                if last != "self" && !scan.locals.contains_key(last) {
                    let declared = self.function(cx.module, last, 0);
                    let resolved = !declared.is_empty();
                    let declared = match resolved {
                        true => declared,
                        false => self.anywhere(last),
                    };
                    name(&written, "function", declared, resolved);
                }
                continue;
            }
            let walk = self.walk(prefix, cx, 0);
            for module in walk.modules.iter().filter_map(|m| self.modules[*m].node) {
                name(&written, "module", vec![module], true);
            }
            match (walk.types, walk.ends, last) {
                (Some((types, at)), _, last) => {
                    if let (Some(last), true) = (last, at + 1 == prefix.len()) {
                        name(&written, "function", self.methods(last, Some(&types)), true);
                    }
                    if prefix[0] != "Self" {
                        name(&written, "type", types, true);
                    }
                }
                (None, Some(module), Some(last)) => {
                    let declared = self.functions.get(&(module, last.to_string()));
                    name(
                        &written,
                        "function",
                        declared.cloned().unwrap_or_default(),
                        true,
                    );
                }
                (None, None, Some(last)) => name(&written, "function", self.anywhere(last), false),
                (None, _, None) => {}
            }
        }
        for (method, on) in &scan.calls {
            let written = format!(".{method}()");
            let receiver = self.receiver(on, scan, cx);
            let of = receiver.map(|types| self.methods(method, Some(&types)));
            match of.filter(|of| !of.is_empty()) {
                Some(of) => name(&written, "function", of, true),
                None => name(&written, "function", self.methods(method, None), false),
            }
        }
        for word in &scan.words {
            name(word, "function", self.anywhere(word), false);
        }
        out
    }

    /// The items a set of features leaves.
    fn left(&self, on: &BTreeSet<&str>) -> Vec<bool> {
        let mut left = Vec::with_capacity(self.nodes.len());
        for n in &self.nodes {
            let outer = n.parent.is_none_or(|p| left[p]);
            left.push(outer && n.cfg.iter().all(|c| c.holds(on)));
        }
        left
    }

    /// The private items of `left` that no other of `left` names.
    fn unused(&self, left: &[bool]) -> Vec<usize> {
        let mut used = vec![false; self.nodes.len()];
        for (at, n) in self.nodes.iter().enumerate().filter(|(at, _)| left[*at]) {
            let named = n.names.iter().flat_map(|named| &named.declared);
            named.filter(|d| **d != at).for_each(|d| used[*d] = true);
        }
        let unused = |at: &usize| {
            let n = &self.nodes[*at];
            n.private && !n.allowed && left[*at] && !used[*at]
        };
        (0..self.nodes.len()).filter(unused).collect()
    }

    /// The gates an item is under, the outermost first.
    fn gates(&self, at: usize) -> String {
        let outer = std::iter::successors(Some(at), |at| self.nodes[*at].parent);
        let mut gates: Vec<String> = outer
            .flat_map(|at| self.nodes[at].cfg.iter())
            .map(|cfg| format!("`{cfg}`"))
            .collect();
        gates.reverse();
        match gates.is_empty() {
            true => "under no gate".to_string(),
            false => format!("under {}", gates.join(" and ")),
        }
    }
}

/// The `[features]` table, as it is written: what each feature enables.
fn table(toml: &str) -> Result<BTreeMap<String, Vec<String>>, String> {
    let mut lines = toml.lines();
    if lines.next() != Some("[features]") {
        return Err("it doesn't start with `[features]`".into());
    }
    let unquoted = |s: &str| {
        let inner = s.strip_prefix('"').and_then(|s| s.strip_suffix('"'));
        inner.unwrap_or(s).to_string()
    };
    let mut out = BTreeMap::new();
    for line in lines {
        let entry = line.split_once(" = ").and_then(|(key, enables)| {
            let enables = enables.strip_prefix('[')?.strip_suffix(']')?;
            let enables = enables.split(", ").filter(|f| !f.is_empty());
            Some((unquoted(key), enables.map(unquoted).collect()))
        });
        let (key, enables) = entry.ok_or(format!("`{line}`"))?;
        if out.insert(key, enables).is_some() {
            return Err(format!("`{line}`, a key again"));
        }
    }
    Ok(out)
}

/// The line of `toml` that `cargo` doesn't read as a feature and what
/// it enables: a key is bare, of letters, digits, `-` and `_`, or a
/// string, and each feature it enables is a string.
fn not_toml(toml: &str) -> Option<&str> {
    let string = |s: &str| {
        let inner = s.strip_prefix('"').and_then(|s| s.strip_suffix('"'));
        inner.is_some_and(|s| !s.contains(['"', '\\']))
    };
    let bare = |c: char| c.is_ascii_alphanumeric() || c == '-' || c == '_';
    let key = |k: &str| string(k) || (!k.is_empty() && k.chars().all(bare));
    let reads = |line: &&str| {
        let entry = line.split_once(" = ").and_then(|(k, enables)| {
            let enables = enables.strip_prefix('[')?.strip_suffix(']')?;
            let mut enables = enables.split(", ").filter(|f| !f.is_empty());
            Some(key(k) && enables.all(string))
        });
        entry != Some(true)
    };
    toml.lines().skip(1).find(reads)
}

/// The features `set` enables through `table`, itself included.
fn enabled<'t>(set: &[&'t str], table: &'t BTreeMap<String, Vec<String>>) -> BTreeSet<&'t str> {
    let mut on = BTreeSet::new();
    let mut next: Vec<&str> = set.to_vec();
    while let Some(f) = next.pop() {
        if on.insert(f) {
            next.extend(table.get(f).into_iter().flatten().map(String::as_str));
        }
    }
    on
}

/// How many features every set of is checked: more than `gen::dts`
/// states in a text.
const EVERY: usize = 10;

/// The sets of `features` to check: every one of up to `EVERY`, else
/// none, each alone, all but each, all, and those `drawn`, each byte's
/// bits over the features in turn. The smallest are first.
fn subsets<'t>(features: &[&'t str], drawn: &[u8]) -> Vec<Vec<&'t str>> {
    let n = features.len().min(63);
    let all = (1u64 << n) - 1;
    let mut masks: Vec<u64> = match n {
        0..=EVERY => (0..=all).collect(),
        _ => {
            let each = (0..n).flat_map(|i| [1 << i, all ^ (1 << i)]);
            let drawn = drawn
                .iter()
                .map(|b| (*b as u64 * 0x0101_0101_0101_0101) & all);
            [0, all].into_iter().chain(each).chain(drawn).collect()
        }
    };
    masks.sort_by_key(|m| (m.count_ones(), *m));
    masks.dedup();
    let of = |mask: u64| {
        let on = features
            .iter()
            .enumerate()
            .filter(|(i, _)| mask >> i & 1 == 1);
        on.map(|(_, f)| *f).collect()
    };
    masks.into_iter().map(of).collect()
}

/// An item's attributes, where a gate and what the gates say in a doc
/// are.
fn attrs_of(item: &mut Item) -> Option<&mut Vec<Attribute>> {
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

/// `attrs` without what the gates add: a `#[cfg]`, and the last line of
/// a doc that says what the item requires, after an empty one where the
/// item has a doc of its own.
fn ungate(attrs: &mut Vec<Attribute>) {
    attrs.retain(|a| !is_cfg(a));
    let requires = |a: &Attribute| doc(a).is_some_and(|line| requires(&line));
    let Some(at) = attrs.iter().position(requires) else {
        return;
    };
    attrs.remove(at);
    if at > 0 && doc(&attrs[at - 1]).is_some_and(|line| line.is_empty()) {
        attrs.remove(at - 1);
    }
}

/// `items` without their gates: those of a module, a block of imports,
/// an `impl`, and of the items of each, where the gates put one.
fn ungated(items: &mut [Item]) {
    for item in items {
        if let Some(attrs) = attrs_of(item) {
            ungate(attrs);
        }
        match item {
            Item::Mod(m) => {
                if let Some((_, items)) = &mut m.content {
                    ungated(items);
                }
            }
            Item::ForeignMod(block) => {
                for item in &mut block.items {
                    match item {
                        ForeignItem::Fn(i) => ungate(&mut i.attrs),
                        ForeignItem::Static(i) => ungate(&mut i.attrs),
                        ForeignItem::Type(i) => ungate(&mut i.attrs),
                        _ => {}
                    }
                }
            }
            Item::Impl(i) => {
                for item in &mut i.items {
                    match item {
                        ImplItem::Const(i) => ungate(&mut i.attrs),
                        ImplItem::Fn(i) => ungate(&mut i.attrs),
                        ImplItem::Type(i) => ungate(&mut i.attrs),
                        _ => {}
                    }
                }
            }
            _ => {}
        }
    }
}

/// The gates add only themselves: without them the gated output is the
/// output of a run without `--cargo-features`.
fn inert(gated: &syn::File, plain: &syn::File) -> Result<(), Finding> {
    let mut bare = gated.clone();
    ungated(&mut bare.items);
    let differs = |(bare, plain): &(&Item, &Item)| {
        bare.to_token_stream().to_string() != plain.to_token_stream().to_string()
    };
    let what = "the gates change more than the gates".to_string();
    if let Some((bare, plain)) = bare.items.iter().zip(&plain.items).find(differs) {
        let (bare, plain) = (spell(bare), spell(plain));
        return Err((what, format!("gated:\n{bare}\n\nungated:\n{plain}")));
    }
    let (with, without) = (bare.items.len(), plain.items.len());
    match with == without {
        true => Ok(()),
        false => Err((what, format!("{with} items gated, and {without} ungated"))),
    }
}

/// The gates of `model` are over the features of `table`, which are
/// those `stated`, and each of which enables features of the table.
fn tabled(
    model: &Model,
    table: &BTreeMap<String, Vec<String>>,
    stated: &BTreeSet<String>,
) -> Result<(), Finding> {
    for n in &model.nodes {
        let mut gated = BTreeSet::new();
        n.cfg.iter().for_each(|c| c.features(&mut gated));
        if let Some(f) = gated.iter().find(|f| !table.contains_key(**f)) {
            let what = "a gate names a feature the table doesn't have";
            return Err((what.into(), format!("`{f}`, on `{}`", n.label)));
        }
    }
    for (f, enables) in table {
        if let Some(other) = enables.iter().find(|e| !table.contains_key(*e)) {
            let what = "the table enables a feature it doesn't have";
            return Err((what.into(), format!("`{other}`, which `{f}` enables")));
        }
    }
    let keys: BTreeSet<String> = table.keys().cloned().collect();
    if keys != *stated {
        let what = "the table's features aren't the ones the IR states";
        return Err((
            what.into(),
            format!("the table has {keys:?}, and the IR {stated:?}"),
        ));
    }
    Ok(())
}

fn features_of(set: &[&str]) -> String {
    match set {
        [] => "no feature".to_string(),
        set => format!("the features `{}`", set.join("`, `")),
    }
}

/// Under each set of features to check, every name an item of the
/// output is left with has a declaration left, every private item left
/// has a use left, but for one that has none with every feature, and a
/// public item is left where the features its doc requires are enabled.
fn closed(
    model: &Model,
    table: &BTreeMap<String, Vec<String>>,
    drawn: &[u8],
) -> Result<(), Finding> {
    let features: Vec<&str> = table.keys().map(String::as_str).collect();
    let everything: Vec<bool> = vec![true; model.nodes.len()];
    let dead = model.unused(&everything);
    for set in subsets(&features, drawn) {
        let on = enabled(&set, table);
        let left = model.left(&on);
        for (at, n) in model.nodes.iter().enumerate().filter(|(at, _)| left[*at]) {
            let gone = |named: &&Named| named.resolved && !named.declared.iter().any(|d| left[*d]);
            let Some(named) = n.names.iter().find(gone) else {
                continue;
            };
            let what = format!("an item names a {} its features leave out", named.what);
            let declared = named.declared[0];
            return Err((
                what,
                format!(
                    "with {}: `{}`, {}, names `{}`, and `{}` is {}",
                    features_of(&set),
                    n.label,
                    model.gates(at),
                    named.name,
                    model.nodes[declared].label,
                    model.gates(declared),
                ),
            ));
        }
        if let Some(at) = model
            .unused(&left)
            .into_iter()
            .find(|at| !dead.contains(at))
        {
            let what = "a private item is left with nothing that uses it".to_string();
            let label = &model.nodes[at].label;
            let gates = model.gates(at);
            let set = features_of(&set);
            return Err((what, format!("with {set}: `{label}`, {gates}")));
        }
        let said = |(at, n): &(usize, &Node)| {
            let enabled = |needs: &BTreeSet<String>| needs.iter().all(|f| on.contains(f.as_str()));
            n.requires
                .as_ref()
                .is_some_and(|needs| enabled(needs) != left[*at])
        };
        if let Some((at, n)) = model.nodes.iter().enumerate().find(said) {
            let what = "a public item's doc doesn't say what its gates require".to_string();
            let needs: Vec<&str> = n.requires.iter().flatten().map(String::as_str).collect();
            return Err((
                what,
                format!(
                    "with {}: `{}`, {}, {}, and its doc requires {}",
                    features_of(&set),
                    n.label,
                    model.gates(at),
                    if left[at] { "is left" } else { "is left out" },
                    features_of(&needs),
                ),
            ));
        }
    }
    Ok(())
}

/// What is wrong with the gates of `gated`, against the same output
/// without them and the table they are written against, whose features
/// are those `stated`.
fn gates(
    gated: &str,
    plain: &str,
    toml: &str,
    stated: &BTreeSet<String>,
    drawn: &[u8],
) -> Result<(), Finding> {
    let parse = |rust: &str| {
        let unparsed = |e: syn::Error| ("the Rust doesn't parse".to_string(), e.to_string());
        syn::parse_file(rust).map_err(unparsed)
    };
    let (gated, plain) = (parse(gated)?, parse(plain)?);
    inert(&gated, &plain)?;
    let no_table = |e: String| ("the `[features]` table isn't one".to_string(), e);
    let table = table(toml).map_err(no_table)?;
    let model = Model::of(&gated)?;
    tabled(&model, &table, stated)?;
    closed(&model, &table, drawn)
}

/// What is wrong with the gates, and then with the table as a file.
fn check(
    gated: &str,
    plain: &str,
    toml: &str,
    stated: &BTreeSet<String>,
    drawn: &[u8],
) -> Result<(), Finding> {
    gates(gated, plain, toml, stated, drawn)?;
    match not_toml(toml) {
        Some(line) => Err((
            "the `[features]` table isn't TOML that `cargo` reads".into(),
            format!("`{line}`"),
        )),
        None => Ok(()),
    }
}

/// A constant: its name in Rust, the features it and what it is in
/// state, and its deprecation, with the note.
type Constant = (String, BTreeSet<String>, Option<Option<String>>);

/// The constants of `items` (IR.md §6), which are in what states
/// `within`.
fn declared(items: &[Decl], within: &BTreeSet<String>, out: &mut Vec<Constant>) {
    let with = |meta: &ts_gen_abi::ir::Meta| -> BTreeSet<String> {
        within.iter().chain(&meta.attrs.feature).cloned().collect()
    };
    let constant = |m: &Member, within: &BTreeSet<String>| {
        let MemberKind::Const(name, _) = &m.kind else {
            return None;
        };
        let features = within.iter().chain(&m.meta.attrs.feature).cloned();
        let deprecated = m.meta.attrs.deprecated.as_ref().map(|d| d.note.clone());
        Some((name.to_uppercase(), features.collect(), deprecated))
    };
    for d in items {
        let (members, within) = match d {
            Decl::Namespace(n) => {
                declared(&n.items, &with(&n.meta), out);
                continue;
            }
            Decl::Module(m) => {
                declared(&m.items, &with(&m.meta), out);
                continue;
            }
            Decl::Class(c) => (&c.members[..], with(&c.meta)),
            Decl::Enum(e) => (&e.members[..], with(&e.meta)),
            Decl::Member(m) => (std::slice::from_ref(m), within.clone()),
            Decl::Alias(_) | Decl::Struct(_) => continue,
        };
        out.extend(members.iter().filter_map(|m| constant(m, &within)));
    }
}

/// The `pub const`s of `items`, a module's and a type's in its `impl`,
/// each with the features of its gates: with those of what it is in too,
/// which are under the gates of `within`, or without for `None`.
fn written(
    items: &[Item],
    within: Option<&BTreeSet<String>>,
    out: &mut Vec<Constant>,
) -> Result<(), String> {
    let with = |attrs: &[Attribute], within: Option<&BTreeSet<String>>| {
        let mut all = BTreeSet::new();
        let cfgs = cfgs(attrs)?;
        cfgs.iter().for_each(|c| c.features(&mut all));
        let all = all.into_iter().map(String::from);
        let outer = within.into_iter().flatten().cloned();
        Ok::<_, String>(outer.chain(all).collect::<BTreeSet<_>>())
    };
    let constant = |name: &syn::Ident, attrs: &[Attribute], within: Option<&BTreeSet<String>>| {
        let deprecated = attrs.iter().find(|a| a.path().is_ident("deprecated"));
        let note = |a: &Attribute| match a.parse_args::<syn::MetaNameValue>() {
            Ok(syn::MetaNameValue {
                value:
                    Expr::Lit(syn::ExprLit {
                        lit: syn::Lit::Str(note),
                        ..
                    }),
                ..
            }) => Some(note.value()),
            _ => None,
        };
        Ok::<_, String>((name.to_string(), with(attrs, within)?, deprecated.map(note)))
    };
    for item in items {
        match item {
            Item::Mod(m) => {
                let inner = with(&m.attrs, within)?;
                if let Some((_, items)) = &m.content {
                    written(items, within.map(|_| &inner), out)?;
                }
            }
            Item::Impl(i) if i.trait_.is_none() => {
                let inner = with(&i.attrs, within)?;
                for member in &i.items {
                    if let ImplItem::Const(c) = member {
                        out.push(constant(&c.ident, &c.attrs, within.map(|_| &inner))?);
                    }
                }
            }
            Item::Const(c) => out.push(constant(&c.ident, &c.attrs, within)?),
            _ => {}
        }
    }
    Ok(())
}

/// Each constant of `ir` is a `pub const` of `gated` that is there only
/// with the features it and what it is in state, each a gate of it or
/// enabled by one in `toml`'s table, and is deprecated as it is in the
/// IR (CONVENTIONS.md, "Constants"). Its own gate is of those features
/// alone: it names no type, and what it is in is gated on what that
/// names. One is found by its name, which the text of `dts::featured`
/// gives no other.
fn constants(ir: &Ir, gated: &str, toml: &str) -> Result<(), Finding> {
    let unparsed = |e: syn::Error| ("the Rust doesn't parse".to_string(), e.to_string());
    let file = syn::parse_file(gated).map_err(unparsed)?;
    let table = table(toml).unwrap_or_default();
    let (mut wanted, mut found, mut own) = (Vec::new(), Vec::new(), Vec::new());
    declared(&ir.items, &BTreeSet::new(), &mut wanted);
    let unread = |cfg| ("a gate isn't one the oracle reads".to_string(), cfg);
    written(&file.items, Some(&BTreeSet::new()), &mut found).map_err(unread)?;
    written(&file.items, None, &mut own).map_err(unread)?;
    let what = "a constant isn't gated and deprecated as the IR states it";
    let says = |(_, features, deprecated): &Constant| {
        let features: Vec<&str> = features.iter().map(String::as_str).collect();
        let deprecated = match deprecated {
            None => "not deprecated".to_string(),
            Some(None) => "deprecated".to_string(),
            Some(Some(note)) => format!("deprecated with {note:?}"),
        };
        format!("under {}, {deprecated}", features_of(&features))
    };
    for want in &wanted {
        let named = |all: &[Constant]| -> Vec<Constant> {
            all.iter().filter(|c| c.0 == want.0).cloned().collect()
        };
        let (named, own) = (named(&found), named(&own));
        let holds = |is: &Constant, own: &Constant| {
            let gates: Vec<&str> = is.1.iter().map(String::as_str).collect();
            let on = enabled(&gates, &table);
            want.1.iter().all(|f| on.contains(f.as_str()))
                && own.1.is_subset(&want.1)
                && is.2 == want.2
        };
        if let ([is], [own]) = (&named[..], &own[..]) {
            if holds(is, own) {
                continue;
            }
        }
        let is = match &named[..] {
            [] => "is no `pub const`".to_string(),
            [one] => format!("is {}", says(one)),
            more => format!("is {} of them", more.len()),
        };
        let detail = format!("`{}` is {} in the IR, and {is}", want.0, says(want));
        return Err((what.to_string(), detail));
    }
    Ok(())
}

/// Every feature `items` state.
fn stated(items: &[Decl], out: &mut BTreeSet<String>) {
    let mut state = |meta: &ts_gen_abi::ir::Meta| out.extend(meta.attrs.feature.iter().cloned());
    for d in items {
        match d {
            Decl::Namespace(n) => state(&n.meta),
            Decl::Module(m) => state(&m.meta),
            Decl::Class(c) => {
                state(&c.meta);
                c.members.iter().for_each(|m| state(&m.meta));
            }
            Decl::Enum(e) => {
                state(&e.meta);
                e.members.iter().for_each(|m| state(&m.meta));
            }
            Decl::Member(m) => state(&m.meta),
            Decl::Alias(a) => state(&a.meta),
            Decl::Struct(s) => {
                state(&s.meta);
                s.fields.iter().for_each(|f| state(&f.meta));
            }
        }
    }
    for d in items {
        match d {
            Decl::Namespace(n) => stated(&n.items, out),
            Decl::Module(m) => stated(&m.items, out),
            _ => {}
        }
    }
}

fn features(ir: &Ir) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    stated(&ir.items, &mut out);
    out
}

/// How many gates the default output of `dts` has, and how many
/// features. The smoke test holds that most texts have both.
pub fn gated(dts: &str) -> (usize, usize) {
    let made = handed(dts).and_then(|ir| generate_from(ir, dts, false, true));
    let Ok(made) = made else {
        return (0, 0);
    };
    let table = table(&made.features.unwrap_or_default()).unwrap_or_default();
    (made.rust.matches("#[cfg(").count(), table.len())
}

fn rust_gates(src: &mut Source) -> Result<(), Failure> {
    let dts = dts::featured(src, For::Rust);
    let drawn: Vec<u8> = (0..8).map(|_| src.byte()).collect();
    stage(&dts);
    dump(&dts);
    let ir = handed(&dts)?;
    let stated = features(&ir);
    for mono in [false, true] {
        let plain = generate_from(ir.clone(), &dts, mono, false)?;
        let gated = generate_from(ir.clone(), &dts, mono, true)?;
        let toml = gated.features.unwrap_or_default();
        let found = check(&gated.rust, &plain.rust, &toml, &stated, &drawn);
        let found = found.and_then(|()| constants(&ir, &gated.rust, &toml));
        if let Err((what, at)) = found {
            let config = config(mono);
            let input = format!("{dts}\n// {config}:\n{}\n{toml}", gated.rust);
            return Err(Failure::new(format!("{what}\n{config}\n\n{at}"), input));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::seed_bytes;

    /// An output as the gates leave one: `r2` enables `streams`, a
    /// method of an ungated type names a gated one, a module is gated
    /// whole, and a private helper is there with either of its users.
    const RUST: &str = r#"
#[allow(unused_imports)]
use js_sys::*;
#[cfg(feature = "streams")]
#[wasm_bindgen]
extern "C" {
    #[doc = " *This API requires the crate feature `streams`.*"]
    pub type Stream;
}
#[cfg(feature = "r2")]
#[wasm_bindgen]
extern "C" {
    #[doc = " *This API requires the crate feature `r2`.*"]
    #[wasm_bindgen(extends = Stream, extends = Object, is_type_of = Stream & { key: string })]
    pub type R2Object;
    #[doc = " The key."]
    #[doc = ""]
    #[doc = " *This API requires the crate feature `r2`.*"]
    #[wasm_bindgen(method, getter)]
    pub fn key(this: &R2Object) -> String;
    #[wasm_bindgen(method, setter)]
    fn set_key(this: &R2Object, val: &str);
    #[wasm_bindgen(method, getter, js_name = "bytes")]
    fn __bytes(this: &R2Object) -> JsValue;
}
#[cfg(feature = "r2")]
impl R2Object {
    #[doc = " *This API requires the crate feature `r2`.*"]
    pub fn new(key: &str) -> R2Object {
        let made: R2Object = JsCast::unchecked_into(js_sys::Object::new());
        made.set_key(key);
        made
    }
    #[doc = " *This API requires the crate feature `r2`.*"]
    pub fn bytes(&self) -> Vec<u8> {
        read(&self.__bytes())
    }
}
#[wasm_bindgen]
extern "C" {
    pub type Message;
    #[cfg(feature = "r2")]
    #[doc = " *This API requires the crate feature `r2`.*"]
    #[wasm_bindgen(method)]
    pub fn body(this: &Message) -> Option<R2Object>;
    #[wasm_bindgen(method)]
    pub fn id(this: &Message) -> String;
}
#[cfg(feature = "d1")]
pub mod d1 {
    #[allow(unused_imports)]
    use super::*;
    #[wasm_bindgen]
    extern "C" {
        #[doc = " *This API requires the crate feature `d1`.*"]
        pub type Db;
        #[cfg(feature = "r2")]
        #[doc = " *This API requires the crate features `d1` and `r2`.*"]
        # [wasm_bindgen (static_method_of = Db)]
        pub fn open(at: &R2Object) -> Db;
        #[wasm_bindgen(method, getter, js_name = "dump")]
        fn __dump(this: &Db) -> JsValue;
    }
    impl Db {
        #[doc = " *This API requires the crate feature `d1`.*"]
        pub fn dump(&self) -> Vec<u8> {
            read(&self.__dump())
        }
    }
}
#[cfg(any(feature = "d1", feature = "r2"))]
fn read(value: &JsValue) -> Vec<u8> {
    ::wasm_bindgen::JsCast::unchecked_into::<::js_sys::Uint8Array>(value.clone()).to_vec()
}
"#;

    const TABLE: &str = "[features]\nd1 = []\nr2 = [\"streams\"]\nstreams = []\n";

    fn lines(rust: &str, keep: impl Fn(usize, &str) -> bool) -> String {
        let kept = rust.lines().enumerate().filter(|(at, l)| keep(*at, l));
        kept.map(|(_, l)| format!("{l}\n")).collect()
    }

    fn is_gate(line: &str) -> bool {
        line.trim_start().starts_with("#[cfg(")
    }

    /// `rust` as a run without the gates writes it, read off its lines.
    fn plain(rust: &str) -> String {
        let all: Vec<&str> = rust.lines().collect();
        let requires = |at: usize| {
            all.get(at)
                .is_some_and(|l| l.contains("*This API requires"))
        };
        lines(rust, |at, l| {
            let blank = l.trim() == "#[doc = \"\"]" && requires(at + 1);
            !is_gate(l) && !requires(at) && !blank
        })
    }

    fn found(gated: &str, plain: &str, toml: &str) -> String {
        let table = table(toml).unwrap_or_default();
        let stated = table.keys().cloned().collect();
        match gates(gated, plain, toml, &stated, &[]) {
            Ok(()) => String::new(),
            Err((what, at)) => format!("{what}: {at}"),
        }
    }

    fn found_in(gated: &str) -> String {
        found(gated, &plain(RUST), TABLE)
    }

    /// What is wrong with the constants of `rust`, for those of `ir`,
    /// where `gl` enables `dom`.
    fn found_constant(ir: &str, rust: &str) -> String {
        let ir = ts_gen_abi::text::parse(&format!("ir 1;\n{ir}")).unwrap();
        let toml = "[features]\ndom = []\ngl = [\"dom\"]\nxml = []\n";
        match constants(&ir, rust, toml) {
            Ok(()) => String::new(),
            Err((what, at)) => format!("{what}: {at}"),
        }
    }

    #[test]
    fn a_constant_is_held_to_the_features_and_the_deprecation_the_ir_states() {
        let ir = "@feature(\"dom\") class Node {
              @feature(\"xml\") @deprecated(\"Use `nodeType`.\") static const k1: u16 = 1;
              static const k2: f64 = 2; }
            @feature(\"gl\") namespace gl { @deprecated const k3: f64 = 3;
              @feature(\"dom\") const k5: f64 = 5; }
            const k4: f64 = 4;";
        let rust = r#"
#[cfg(feature = "dom")]
impl Node {
    #[cfg(feature = "xml")]
    #[deprecated(note = "Use `nodeType`.")]
    pub const K1: u16 = 1u16;
    pub const K2: f64 = 2.0;
}
#[cfg(feature = "gl")]
pub mod gl {
    #[deprecated]
    pub const K3: f64 = 3.0;
    pub const K5: f64 = 5.0;
}
pub const K4: f64 = 4.0;
"#;
        assert_eq!(found_constant(ir, rust), "");
        let what = "a constant isn't gated and deprecated as the IR states it";
        let without = |line: &str| lines(rust, |_, l| l.trim() != line);
        assert_eq!(
            found_constant(ir, &without("#[cfg(feature = \"xml\")]")),
            format!("{what}: `K1` is under the features `dom`, `xml`, deprecated with \"Use `nodeType`.\" in the IR, and is under the features `dom`, deprecated with \"Use `nodeType`.\"")
        );
        assert_eq!(
            found_constant(ir, &without("#[cfg(feature = \"dom\")]")),
            format!("{what}: `K1` is under the features `dom`, `xml`, deprecated with \"Use `nodeType`.\" in the IR, and is under the features `xml`, deprecated with \"Use `nodeType`.\"")
        );
        assert_eq!(
            found_constant(ir, &without("#[deprecated]")),
            format!("{what}: `K3` is under the features `gl`, deprecated in the IR, and is under the features `gl`, not deprecated")
        );
        assert_eq!(
            found_constant(ir, &without("pub const K4: f64 = 4.0;")),
            format!(
                "{what}: `K4` is under no feature, not deprecated in the IR, and is no `pub const`"
            )
        );
        let gated = rust.replace("pub const K4", "#[cfg(feature = \"gl\")]\npub const K4");
        assert_eq!(
            found_constant(ir, &gated),
            format!("{what}: `K4` is under no feature, not deprecated in the IR, and is under the features `gl`, not deprecated")
        );
        // What a constant is in is gated on what that names too.
        let named = rust.replace(
            "#[cfg(feature = \"dom\")]",
            "#[cfg(all(feature = \"dom\", feature = \"gl\"))]",
        );
        assert_eq!(found_constant(ir, &named), "");
    }

    #[test]
    fn gates_that_hold_are_taken() {
        assert_eq!(found_in(RUST), "");
    }

    #[test]
    fn a_gate_left_out_is_found() {
        let gates: Vec<usize> = (0..RUST.lines().count())
            .filter(|at| is_gate(RUST.lines().nth(*at).unwrap()))
            .collect();
        assert_eq!(gates.len(), 7);
        for gate in gates {
            let without = lines(RUST, |at, _| at != gate);
            assert_ne!(found_in(&without), "", "{without}");
        }
        let body = RUST.replacen("    #[cfg(feature = \"r2\")]\n", "", 1);
        let named = "an item names a type its features leave out: with no feature: `fn body(this: &Message) -> Option<R2Object>`, under no gate, names `R2Object`, and `type R2Object` is under `feature = \"r2\"`";
        assert_eq!(found_in(&body), named);
        let helper = RUST.replace("#[cfg(any(feature = \"d1\", feature = \"r2\"))]\n", "");
        let unused = "a private item is left with nothing that uses it: with no feature: `fn read`, under no gate";
        assert_eq!(found_in(&helper), unused);
    }

    #[test]
    fn a_gate_too_many_is_found() {
        let message = "    pub type Message;\n";
        let gated = RUST.replace(message, &format!("    #[cfg(feature = \"d1\")]\n{message}"));
        let named = "an item names a type its features leave out: with no feature: `fn id(this: &Message) -> String`, under no gate, names `Message`, and `type Message` is under `feature = \"d1\"`";
        assert_eq!(found_in(&gated), named);
        let id = "    #[wasm_bindgen(method)]\n    pub fn id(";
        let gated = RUST.replace(id, &format!("    #[cfg(feature = \"streams\")]\n{id}"));
        let said = "a public item's doc doesn't say what its gates require: with no feature: `fn id(this: &Message) -> String`, under `feature = \"streams\"`, is left out, and its doc requires no feature";
        assert_eq!(found_in(&gated), said);
        // The helper's users are under `d1` and `r2`, and none under
        // `streams`, or under no `d1`.
        let wide = RUST.replace(
            "feature = \"r2\"))]",
            "feature = \"r2\", feature = \"streams\"))]",
        );
        let unused = "a private item is left with nothing that uses it: with the features `streams`: `fn read`, under `any(feature = \"d1\", feature = \"r2\", feature = \"streams\")`";
        assert_eq!(found_in(&wide), unused);
        let narrow = RUST.replace(
            "any(feature = \"d1\", feature = \"r2\")",
            "feature = \"r2\"",
        );
        let called = "an item names a function its features leave out: with the features `d1`: `fn dump(&self) -> Vec<u8>, in impl Db, in mod d1`, under `feature = \"d1\"`, names `read`, and `fn read` is under `feature = \"r2\"`";
        assert_eq!(found_in(&narrow), called);
    }

    #[test]
    fn a_name_that_is_no_type_names_none() {
        let more = r#"
pub enum Kind { R2Object, Stream(String), Db { db: f64 } }
pub struct Holder<Stream> { r2_object: Stream }
impl<R2Object> Holder<R2Object> {
    pub fn kind(&self, Stream: f64) -> Kind {
        let Db = Stream;
        match Db > 0.0 {
            true => Kind::R2Object,
            false => Kind::Db { db: Db },
        }
    }
}
pub fn open(db: f64) -> f64 { db }
"#;
        let gated = format!("{RUST}{more}");
        assert_eq!(found(&gated, &plain(&gated), TABLE), "");
        // The same names where each is a type.
        let named = "pub fn take(kind: Kind) -> Option<d1::Db> { None }\n";
        let gated = format!("{RUST}{more}{named}");
        let left = "an item names a module its features leave out: with no feature: `fn take`, under no gate, names `d1::Db`, and `mod d1` is under `feature = \"d1\"`";
        assert_eq!(found(&gated, &plain(&gated), TABLE), left);
    }

    #[test]
    fn what_the_gates_change_beside_themselves_is_found() {
        let renamed = plain(RUST).replace("pub fn id(", "pub fn ident(");
        let changed = found(RUST, &renamed, TABLE);
        assert!(
            changed.starts_with("the gates change more than the gates: gated:"),
            "{changed}"
        );
        let field = RUST.replace(
            "pub type Message;",
            "pub type Message;\n    #[cfg(feature = \"d1\")]\n    pub static LEVEL: f64;",
        );
        assert_eq!(found(&field, &plain(&field), TABLE), "a public item's doc doesn't say what its gates require: with no feature: `static LEVEL`, under `feature = \"d1\"`, is left out, and its doc requires no feature");
        let unread = RUST.replace("#[cfg(feature = \"d1\")]", "#[cfg(not(feature = \"d1\"))]");
        assert_eq!(
            found(&unread, &plain(&unread), TABLE),
            "a gate isn't one the oracle reads: `not (feature = \"d1\")`, on `mod d1`"
        );
    }

    #[test]
    fn the_table_is_held_to_the_gates_and_to_the_features_stated() {
        let none = "[features]\nd1 = []\nr2 = []\n";
        assert_eq!(
            found_in_table(none),
            "a gate names a feature the table doesn't have: `streams`, on `extern \"C\"`"
        );
        let other = "[features]\nd1 = []\nr2 = [\"kv\"]\nstreams = []\n";
        assert_eq!(
            found_in_table(other),
            "the table enables a feature it doesn't have: `kv`, which `r2` enables"
        );
        // Without `r2 = ["streams"]`, `R2Object` extends a type left out.
        let flat = "[features]\nd1 = []\nr2 = []\nstreams = []\n";
        assert!(found_in_table(flat).starts_with("an item names a type its features leave out: with the features `r2`: `type R2Object`"), "{}", found_in_table(flat));
        let stated = ["d1", "kv", "r2", "streams"].map(str::to_string).into();
        let more = gates(RUST, &plain(RUST), TABLE, &stated, &[]).unwrap_err();
        assert_eq!(more.0, "the table's features aren't the ones the IR states");
        assert_eq!(not_toml(TABLE), None);
        assert_eq!(
            not_toml("[features]\n\"x+y\" = [\"v1.2\"]\n_z = []\n9p = []\n"),
            None
        );
        assert_eq!(
            not_toml("[features]\nkv = []\nx+y = []\n"),
            Some("x+y = []")
        );
        assert_eq!(not_toml("[features]\nv1.2 = []\n"), Some("v1.2 = []"));
    }

    fn found_in_table(toml: &str) -> String {
        found(RUST, &plain(RUST), toml)
    }

    #[test]
    fn every_set_of_a_few_features_is_checked_and_some_of_many() {
        let few = ["a", "b", "c"];
        assert_eq!(subsets(&few, &[]).len(), 8);
        assert_eq!(subsets(&few, &[])[0], [""; 0]);
        let many = ["a", "b", "c", "d", "e", "f", "g", "h", "i", "j", "k"];
        let sets = subsets(&many, &[0b0101_0101, 0b0000_0001]);
        assert_eq!(sets.len(), 2 + 11 + 11 + 2);
        assert!(sets.contains(&vec!["a", "i"]), "{sets:?}");
        assert!(
            sets.contains(&vec!["a", "c", "e", "g", "i", "k"]),
            "{sets:?}"
        );
        let table = table(TABLE).unwrap();
        let on: Vec<&str> = enabled(&["r2"], &table).into_iter().collect();
        assert_eq!(on, ["r2", "streams"]);
    }

    /// The generated Rust of a seed, with and without its gates, and
    /// its table: of the seeds whose gates hold.
    fn generated(seed: u64) -> Option<(String, String, String, BTreeSet<String>)> {
        let bytes = seed_bytes(seed);
        let dts = dts::featured(&mut Source::new(&bytes), For::Rust);
        let ir = handed(&dts).ok()?;
        let stated = features(&ir);
        let plain = generate_from(ir.clone(), &dts, false, false).ok()?.rust;
        let gated = generate_from(ir, &dts, false, true).ok()?;
        let toml = gated.features?;
        let holds = gates(&gated.rust, &plain, &toml, &stated, &[]).is_ok();
        holds.then_some((gated.rust, plain, toml, stated))
    }

    /// The oracle finds each gate of a generated output left out alone,
    /// so each is read, and a gate added to a type that needs none.
    #[test]
    fn a_gate_of_generated_rust_left_out_or_added_is_found() {
        let (mut left_out, mut added, mut private) = (0, 0, 0);
        for seed in 0..40 {
            let Some((gated, plain, toml, stated)) = generated(seed) else {
                continue;
            };
            let all: Vec<&str> = gated.lines().collect();
            let found = |rust: &str| gates(rust, &plain, &toml, &stated, &[]).is_err();
            for gate in (0..all.len()).filter(|at| is_gate(all[*at])) {
                let without = lines(&gated, |at, _| at != gate);
                assert!(
                    found(&without),
                    "seed {seed}, without line {gate}:\n{gated}"
                );
                left_out += 1;
                let after = all[gate + 1..]
                    .iter()
                    .find(|l| !l.trim_start().starts_with('#'));
                private += usize::from(after.is_some_and(|l| l.trim_start().starts_with("fn ")));
            }
            // A feature a type that requires none is gated on.
            let Some(feature) = stated.first() else {
                continue;
            };
            let free = |at: &usize| {
                let ty = all[*at].trim_start().starts_with("pub type ");
                let attrs = all[..*at]
                    .iter()
                    .rev()
                    .take_while(|l| l.trim_start().starts_with('#'));
                let inside = all[..*at].iter().rev().find(|l| !l.starts_with(' '));
                let gated = attrs.chain(inside).any(|l| l.contains("feature"));
                let outer = all[..*at]
                    .iter()
                    .any(|l| l.starts_with("#[cfg(") || l.contains("mod "));
                ty && !gated && !outer
            };
            for ty in (0..all.len()).filter(free) {
                let gate = format!("#[cfg(feature = {feature:?})]");
                let with = lines(&gated, |_, _| true).replacen(
                    all[ty],
                    &format!("{gate}\n{}", all[ty]),
                    1,
                );
                assert!(
                    found(&with),
                    "seed {seed}, with a gate on line {ty}:\n{gated}"
                );
                added += 1;
            }
        }
        assert!(
            left_out > 100 && added > 20 && private > 0,
            "{left_out} gates left out, {private} of them a private item's, and {added} added"
        );
    }
}
