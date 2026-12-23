//! Names under growth: a `.d.ts` with declarations added names what it
//! declared before the same (LOWERING.md, "Declared and named").
//!
//! A name is what a user of the bindings writes, or what the bridge links
//! by: a declaration's path, an enum arm and its index, a member's key,
//! and each public item of the Rust. The names of a text are a map, and
//! the text grown has every entry of it.

use std::collections::BTreeMap;
use std::sync::OnceLock;

use ts_gen::lower::{lower_with, Options};
use ts_gen_abi::ir::Ir;
use ts_gen_abi::json::{self, Json};
use ts_gen_abi::profile::Profile;

use crate::gen::dts::{self, For};
use crate::oracle::names::{field, string};
use crate::{gaps, stage, Failure, Oracle, Source};

pub const GROWTH: Oracle = Oracle {
    name: "names-grow",
    about: "a `.d.ts` with declarations added names what it declared before the same",
    check: grows,
    cost: 100,
};

pub const EXTEND: Oracle = Oracle {
    name: "names-extend",
    about: "a `.d.ts` with members added to its classes and interfaces names their other members the same",
    check: extends,
    cost: 100,
};

/// The line of a growth case that the added text follows.
pub const ADDED: &str = "//! @added";

pub type Names = BTreeMap<String, String>;

/// The entry of names two members of which have one key, so that the key
/// names neither.
const SHARED: &str = "ir key shared";

fn std_ir() -> &'static Ir {
    static STD: OnceLock<Ir> = OnceLock::new();
    STD.get_or_init(|| ts_gen_abi::text::parse(ts_gen_abi::STD_IR).unwrap())
}

/// The IR of `dts` against the standard library, as `ts-gen --lang`
/// lowers it.
fn lower(dts: &str) -> Result<Ir, Failure> {
    let parsed = ts_gen::parse_source(dts, None);
    let (module, gctx) =
        parsed.map_err(|e| Failure::new(format!("the text doesn't parse\n{e}"), dts))?;
    if gctx.diagnostics.has_errors() {
        let errors = gctx.diagnostics.render(false);
        return Err(Failure::new(format!("the text has errors\n{errors}"), dts));
    }
    let opts = Options {
        with: vec![std_ir().clone()],
        ..Default::default()
    };
    Ok(lower_with(&module, &gctx, &opts).ir)
}

fn list<'j>(j: &'j Json, key: &str) -> &'j [Json] {
    match field(j, key) {
        Some(Json::Arr(items)) => items,
        _ => &[],
    }
}

/// The names of the lowered JSON, which is what a generator reads.
fn ir_names(ir: &Ir, out: &mut Names) {
    let lowered = json::lower_with(ir, &[std_ir()], &Profile::default());
    for d in list(&lowered, "decls") {
        let kind = string(d, "kind").unwrap_or_default();
        let module = string(d, "module").unwrap_or_default();
        let Some(path) = string(d, "path") else {
            let spec = string(d, "spec").unwrap_or_default();
            out.insert(format!("ir module {spec:?}"), String::new());
            continue;
        };
        out.insert(format!("ir decl {module:?} {path}"), kind.to_string());
        let arms = field(d, "layout").map_or(&[][..], |l| list(l, "arms"));
        for arm in arms {
            let name = string(arm, "name").unwrap_or_default();
            let index = match field(arm, "index") {
                Some(Json::Int(i)) => i.to_string(),
                _ => String::new(),
            };
            out.insert(format!("ir arm {module:?} {path}.{name}"), index);
        }
    }
    for m in list(&lowered, "members") {
        // A constant has no key (§6): it's named where it's declared, as
        // its type and value.
        let Some(key) = string(m, "key") else {
            let text = |k| field(m, k).map_or(String::new(), |j| j.pretty().trim().to_string());
            let at = ["scope", "namespace", "owner", "name"].map(text).join(" ");
            let value = ["type", "value"].map(text).join(" = ");
            out.insert(format!("ir const {at}"), value);
            continue;
        };
        let module = string(m, "module").unwrap_or_default();
        let shared = out.insert(format!("ir key {module:?} {key}"), String::new());
        if shared.is_some() {
            out.insert(SHARED.to_string(), String::new());
        }
    }
}

fn tokens(t: &impl quote::ToTokens) -> String {
    t.to_token_stream().to_string()
}

fn public(vis: &syn::Visibility) -> bool {
    matches!(vis, syn::Visibility::Public(_))
}

/// A `wasm_bindgen` attribute's value of `key`.
fn attribute(attrs: &[syn::Attribute], key: &str) -> Option<String> {
    let mut found = None;
    for attr in attrs.iter().filter(|a| a.path().is_ident("wasm_bindgen")) {
        let _ = attr.parse_nested_meta(|meta| {
            let named = meta.path.is_ident(key);
            if meta.input.peek(syn::Token![=]) {
                let value = meta.value()?.parse::<syn::Expr>()?;
                if named {
                    found = Some(tokens(&value));
                }
            }
            Ok(())
        });
    }
    found
}

/// What a function is called through: the type of its receiver, or the
/// one it's a static method of.
fn receiver(attrs: &[syn::Attribute], sig: &syn::Signature) -> Option<String> {
    let this = sig.inputs.first().and_then(|a| match a {
        syn::FnArg::Typed(p) if tokens(&p.pat) == "this" => match &*p.ty {
            syn::Type::Reference(r) => Some(tokens(&r.elem)),
            t => Some(tokens(t)),
        },
        _ => None,
    });
    this.or_else(|| attribute(attrs, "static_method_of"))
        .or_else(|| constructed(attrs, sig))
}

/// The type a constructor gives, alone or as what a `Result` holds.
fn constructed(attrs: &[syn::Attribute], sig: &syn::Signature) -> Option<String> {
    let mut constructor = false;
    for attr in attrs.iter().filter(|a| a.path().is_ident("wasm_bindgen")) {
        let _ = attr.parse_nested_meta(|meta| {
            constructor |= meta.path.is_ident("constructor");
            if meta.input.peek(syn::Token![=]) {
                meta.value()?.parse::<syn::Expr>()?;
            }
            Ok(())
        });
    }
    let syn::ReturnType::Type(_, ty) = &sig.output else {
        return None;
    };
    let syn::Type::Path(p) = &**ty else {
        return None;
    };
    let last = p.path.segments.last().filter(|_| constructor)?;
    match &last.arguments {
        syn::PathArguments::AngleBracketed(args) if last.ident == "Result" => {
            args.args.first().map(tokens)
        }
        _ => Some(tokens(ty)),
    }
}

/// The public items of generated Rust, each by its path: a function with
/// its signature, a type with its kind, an enum's variant with its
/// fields.
struct Rust<'a> {
    config: &'a str,
    out: &'a mut Names,
}

impl Rust<'_> {
    fn add(&mut self, scope: &str, name: impl std::fmt::Display, value: String) {
        let config = self.config;
        self.out.insert(format!("{config} {scope}{name}"), value);
    }

    fn items(&mut self, scope: &str, items: &[syn::Item]) {
        for item in items {
            match item {
                syn::Item::Mod(m) if public(&m.vis) => {
                    self.add(scope, format!("mod {}", m.ident), String::new());
                    if let Some((_, items)) = &m.content {
                        self.items(&format!("{scope}{}::", m.ident), items);
                    }
                }
                syn::Item::ForeignMod(block) => self.block(scope, block),
                syn::Item::Fn(f) if public(&f.vis) => {
                    self.add(scope, &f.sig.ident, tokens(&f.sig));
                }
                syn::Item::Type(t) if public(&t.vis) => self.add(scope, &t.ident, "type".into()),
                syn::Item::Struct(s) if public(&s.vis) => {
                    self.add(scope, &s.ident, "type".into());
                }
                syn::Item::Trait(t) if public(&t.vis) => self.add(scope, &t.ident, "trait".into()),
                syn::Item::Const(c) if public(&c.vis) => self.add(scope, &c.ident, tokens(&c.ty)),
                syn::Item::Enum(e) if public(&e.vis) => {
                    self.add(scope, &e.ident, "type".into());
                    for v in &e.variants {
                        let name = format!("{}::{}", e.ident, v.ident);
                        self.add(scope, name, tokens(&v.fields));
                    }
                }
                syn::Item::Impl(i) if i.trait_.is_none() => {
                    let owner = match &*i.self_ty {
                        syn::Type::Path(p) => p.path.segments.last().map(|s| s.ident.to_string()),
                        _ => None,
                    };
                    let owner = owner.unwrap_or_else(|| tokens(&i.self_ty));
                    for item in &i.items {
                        match item {
                            syn::ImplItem::Fn(f) if public(&f.vis) => {
                                let name = format!("{owner}::{}", f.sig.ident);
                                self.add(scope, name, tokens(&f.sig));
                            }
                            syn::ImplItem::Const(c) if public(&c.vis) => {
                                self.add(scope, format!("{owner}::{}", c.ident), tokens(&c.ty));
                            }
                            _ => {}
                        }
                    }
                }
                _ => {}
            }
        }
    }

    fn block(&mut self, scope: &str, block: &syn::ItemForeignMod) {
        for item in &block.items {
            match item {
                syn::ForeignItem::Type(t) if public(&t.vis) => {
                    self.add(scope, &t.ident, "type".into());
                }
                syn::ForeignItem::Fn(f) if public(&f.vis) => {
                    let name = match receiver(&f.attrs, &f.sig) {
                        Some(owner) => format!("{owner}::{}", f.sig.ident),
                        None => f.sig.ident.to_string(),
                    };
                    self.add(scope, name, tokens(&f.sig));
                }
                _ => {}
            }
        }
    }
}

fn rust_names(ir: &Ir, mono: bool, dts: &str, out: &mut Names) -> Result<(), Failure> {
    let config = if mono { "mono" } else { "rust" };
    let fails = |e: String| Failure::new(format!("the generator fails ({config})\n{e}"), dts);
    let options = ts_gen_wasm_bindgen::GenerateOptions::new()
        .experimental_generic_mono(mono)
        .fallible(mono);
    let generated = ts_gen_wasm_bindgen::generate_from_ir(ir.clone(), None, |_| {}, &options);
    let (rust, _) = generated.map_err(|e| fails(e.to_string()))?;
    let file = syn::parse_file(&rust).map_err(|e| fails(format!("its Rust doesn't parse: {e}")))?;
    Rust { config, out }.items("", &file.items);
    Ok(())
}

/// Every name `dts` generates: the lowered JSON's, and the Rust's by
/// default and with `--experimental-generic-mono --fallible`.
pub fn names(dts: &str) -> Result<Names, Failure> {
    let ir = lower(dts)?;
    let mut out = Names::new();
    ir_names(&ir, &mut out);
    rust_names(&ir, false, dts, &mut out)?;
    rust_names(&ir, true, dts, &mut out)?;
    Ok(out)
}

/// The names of `base` that `grown` doesn't have, or has as something
/// else: each as a line.
pub fn renamed(base: &Names, grown: &Names) -> Vec<String> {
    let mut out = Vec::new();
    for (name, value) in base {
        match grown.get(name) {
            Some(v) if v == value => {}
            Some(v) => out.push(format!("{name}\n    was {value}\n    is  {v}")),
            None => out.push(format!("{name}\n    is gone")),
        }
    }
    out
}

/// `grown`, which is `base` with declarations added, has `base`'s names.
pub fn check(base: &str, grown: &str) -> Result<(), Failure> {
    let input = format!(
        "{base}{ADDED}\n{}",
        grown.strip_prefix(base).unwrap_or(grown)
    );
    let lines = renamed(&names(base)?, &names(grown)?);
    if lines.is_empty() {
        return Ok(());
    }
    let n = lines.len();
    let shown = lines
        .iter()
        .take(12)
        .cloned()
        .collect::<Vec<_>>()
        .join("\n");
    let more = match n.saturating_sub(12) {
        0 => String::new(),
        more => format!("\nand {more} more"),
    };
    let message = format!("an addition renames what was declared: {n} names\n{shown}{more}");
    Err(Failure::new(message, input))
}

/// A growth case's base and grown texts: what is before its [`ADDED`]
/// line, and the whole.
pub fn case(text: &str) -> Option<(String, String)> {
    let at = text.find(ADDED)?;
    let base = text[..at].to_string();
    let added = text[at..].split_once('\n').map_or("", |(_, rest)| rest);
    Some((base.clone(), base + added))
}

fn grows(src: &mut Source) -> Result<(), Failure> {
    let (base, grown) = dts::grown(src, For::Ir { strict: false }, false);
    survives(&base, &grown)
}

fn extends(src: &mut Source) -> Result<(), Failure> {
    let (base, grown) = dts::grown(src, For::Ir { strict: false }, true);
    survives(&base, &grown)
}

fn survives(base: &str, grown: &str) -> Result<(), Failure> {
    stage(grown);
    // What a text lowers to and generates is the other oracles'; this one
    // takes a text both sides of which do.
    let (Ok(before), Ok(after)) = (names(base), names(grown)) else {
        return Ok(());
    };
    if gaps::key_shared(after.contains_key(SHARED)) || renamed(&before, &after).is_empty() {
        return Ok(());
    }
    check(base, grown)
}
