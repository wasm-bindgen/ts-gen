//! The lowered JSON and the bridge name one protocol (IR.md §19): a
//! language module written from the JSON alone links.
//!
//! A generator that isn't written in Rust has the JSON and nothing else, so
//! the module here is made from it and never from the layout API, which the
//! JSON and the bridge are both written over and so always agrees with
//! itself. It imports every `{"module", "name"}` the JSON gives, typed as
//! the JSON types it, and exports every name the JSON asks of the language.
//! A name, or a type, the two sides spell apart is then an error of the
//! bridge's.
//!
//! What the JSON types: a member (`sig.core`), a box operation of a
//! declaration or a function type (`params`, `results`), and a function
//! type's `call` and `trampoline` (`op.core`). What it only names is
//! imported with the type the bridge reports for it, so its name is checked
//! and its type isn't: a box's `box` and `unbox`, a future's operations and
//! a `throws`' tag or `read` and `set`. Two names are put together as §19
//! spells them, since the JSON gives their parts: `("tw:new", key)` for a
//! `construct`, and `tw:drop:` of a provided function type's `fn` or of an
//! exported class's `path`. Those two are renamed as the profile has them
//! (§12), and every other name is the JSON's own. A member with a
//! parameter of a payload enum is imported whole: the JSON says which
//! parameters have a variant per arm and names no variant of one (§7).
//!
//! Under `mangle` (§19) each import the JSON gives is a symbol, a member's
//! its `symbol`, and the one put together is mangled here. Every one is a C
//! identifier of the profile's module that reads back as one name, a
//! member's as its key, and is that name mangled. An export is declared by
//! the name a `rename` gives its default, as written, and any other by its
//! default: under `mangle` as the symbol that reads back as it. The default
//! of a member is its key, and of a trampoline `tw:call:` of its `fn`.

use std::collections::BTreeMap;
use std::fmt::Write;
use std::iter::Peekable;
use std::str::Chars;

use ts_gen_abi::ir::*;
use ts_gen_abi::json::{self, Json};
use ts_gen_abi::layout::{FuncType, ValType};
use ts_gen_abi::profile::{Profile, Results};
use ts_gen_abi::validate::validate;
use ts_gen_abi::{mangle, protocol};
use ts_gen_bridge::Error;

use crate::gen::{profile, valid};
use crate::oracle::downstream::{case, limit, parses, unlisted, Outcome};
use crate::{gaps, lang, stage, Failure, Oracle, Source};

pub const NAMES: Oracle = Oracle {
    name: "names-link",
    about: "a language module written from the lowered JSON alone links: the bridge takes each name, with the JSON's type",
    check: names,
    cost: 40,
};

pub(crate) fn field<'j>(j: &'j Json, key: &str) -> Option<&'j Json> {
    match j {
        Json::Obj(fields) => fields.iter().find(|(k, _)| k == key).map(|(_, v)| v),
        _ => None,
    }
}

pub(crate) fn string<'j>(j: &'j Json, key: &str) -> Option<&'j str> {
    match field(j, key)? {
        Json::Str(s) => Some(s),
        _ => None,
    }
}

/// A list of value types, each in WAT with its GC definitions inline.
fn wire(j: &Json, key: &str) -> Option<Vec<String>> {
    let Json::Arr(vs) = field(j, key)? else {
        return None;
    };
    let text = |v: &Json| match v {
        Json::Str(s) => Some(s.clone()),
        _ => None,
    };
    vs.iter().map(text).collect()
}

#[derive(Clone, Debug, Default, PartialEq)]
struct Sig {
    params: Vec<String>,
    results: Vec<String>,
}

/// The core type of `j`: `params` and `results`, which a signature has
/// under `core`. `None` for one the JSON has an `error` for.
fn core(j: &Json) -> Option<Sig> {
    let j = field(j, "core").unwrap_or(j);
    Some(Sig {
        params: wire(j, "params")?,
        results: wire(j, "results")?,
    })
}

/// `j` as an import's `{"module", "name"}`.
pub(crate) fn import_name(j: &Json) -> Option<(&str, &str)> {
    match j {
        Json::Obj(fields) if fields.len() == 2 => Some((string(j, "module")?, string(j, "name")?)),
        _ => None,
    }
}

struct Import {
    module: String,
    name: String,
    tag: bool,
    sig: Sig,
    /// Whether the JSON types it. One it only names takes the type the
    /// bridge reports, half by half: `learned` counts them.
    typed: bool,
    learned: u8,
    /// Whether the name is put together from parts the JSON gives.
    parts: bool,
    /// Where the JSON gives it.
    at: String,
}

impl Import {
    /// The import as the bridge names it: read back, when `mangled` (§19).
    fn what(&self, mangled: bool) -> String {
        let read = mangle::import_of(&self.name).filter(|_| mangled);
        let (module, name) = read.unwrap_or((self.module.clone(), self.name.clone()));
        format!("(\"{module}\", \"{name}\")")
    }
}

struct Export {
    /// The name before the profile's: a member's key, or the protocol's.
    default: String,
    /// The name the language declares it by.
    name: String,
    sig: Sig,
    /// Whether the name is put together from parts the JSON gives.
    parts: bool,
    at: String,
}

fn identifier(s: &str) -> bool {
    let word = |c: char| c.is_ascii_alphanumeric() || c == '_';
    s.starts_with(|c: char| word(c) && !c.is_ascii_digit()) && s.chars().all(word)
}

/// What a language module imports and exports: here, what the JSON has it
/// do.
#[derive(Default)]
pub(crate) struct Named {
    imports: Vec<Import>,
    exports: Vec<Export>,
    /// A name the JSON types two ways.
    clash: Option<String>,
    /// `mangle` (§12): each name no `rename` gives an export is a symbol.
    mangled: bool,
    /// `rename` (§12): the name of an export, by its default.
    renames: BTreeMap<String, String>,
    /// A name that isn't the profile's of its default (§19).
    misnamed: Option<String>,
    /// Where the JSON gives an import that is left out.
    left_out: Vec<String>,
    /// `results = single` (§12): a core type has one result.
    single: bool,
    /// The module is its imports alone: the bridge has taken them all once
    /// it asks for an export.
    pub(crate) imports_only: bool,
}

/// Whether `j`, or a layout in it, is one `test` takes.
pub(crate) fn holds(j: &Json, test: fn(&Json) -> bool) -> bool {
    match j {
        Json::Arr(xs) => xs.iter().any(|x| holds(x, test)),
        Json::Obj(fields) => test(j) || fields.iter().any(|(_, v)| holds(v, test)),
        _ => false,
    }
}

impl Named {
    /// An import the JSON types as `sig`, or one it only names, which
    /// `sig` is a first guess for.
    fn import(
        &mut self,
        at: &str,
        (module, name): (&str, &str),
        typed: bool,
        sig: Sig,
    ) -> &mut Import {
        let same = |i: &Import| i.module == module && i.name == name;
        let Some(found) = self.imports.iter().position(same) else {
            self.imports.push(Import {
                module: module.into(),
                name: name.into(),
                tag: false,
                typed,
                sig,
                learned: 0,
                parts: false,
                at: at.into(),
            });
            return self.imports.last_mut().unwrap();
        };
        let i = &mut self.imports[found];
        match (i.typed, typed) {
            (false, true) => (i.sig, i.typed, i.at) = (sig, true, at.into()),
            (true, true) if i.sig != sig => {
                self.clash = Some(format!(
                    "{} is {:?} at {} and {sig:?} at {at}",
                    i.what(self.mangled),
                    i.sig,
                    i.at
                ));
            }
            _ => {}
        }
        i
    }

    /// The type §13 and §16 give an operation that `j` only names under
    /// `key`, from the layout `j` has: where the bridge's report starts
    /// from, and not a check of it.
    fn guess(&self, j: &Json, key: &str) -> Sig {
        let host = || vec!["externref".to_string()];
        let of = |key| field(j, key).and_then(|v| wire(v, "wire"));
        let of = |key| of(key).unwrap_or_default();
        let (params, mut results) = match key {
            "box" => (of("inner"), host()),
            "unbox" => (host(), of("inner")),
            "get" => (host(), [vec!["i32".into()], of("value")].concat()),
            "resolve" => ([host(), of("value")].concat(), Vec::new()),
            "new" => (Vec::new(), [host(), host()].concat()),
            _ => (Vec::new(), Vec::new()),
        };
        if self.single {
            results.truncate(1);
        }
        Sig { params, results }
    }

    /// The export `default`, as the `name` the JSON gives it, or put
    /// together from its parts.
    fn export(&mut self, at: &str, default: &str, name: Option<&str>, sig: Sig) {
        match self.exports.iter().find(|x| x.default == default) {
            Some(x) if x.sig != sig => {
                self.clash = Some(format!(
                    "the export `{default}` is {:?} at {} and {sig:?} at {at}",
                    x.sig, x.at
                ));
            }
            Some(_) => {}
            None => self.exports.push(Export {
                default: default.into(),
                name: name.unwrap_or(default).into(),
                sig,
                parts: name.is_none(),
                at: at.into(),
            }),
        }
    }

    /// What is wrong with `name` as the export `default` (§19): the name
    /// a `rename` gives it is as written, and any other is the default, or
    /// under `mangle` the C identifier that reads back as it.
    fn undeclared(&self, default: &str, name: &str) -> Option<String> {
        let wrong = match self.renames.get(default) {
            Some(to) if to == name => return None,
            Some(to) => format!("`rename` gives it `{to}`"),
            None if !self.mangled && name == default => return None,
            None if !self.mangled => "it isn't its default".into(),
            None if !identifier(name) => "it is no C identifier".into(),
            None => match mangle::export_of(name) {
                Some(read) if read == default && mangle::export(default) == name => return None,
                Some(read) if read == default => "it reads back as another symbol's".into(),
                Some(read) => format!("it reads back as `{read}`"),
                None => "it doesn't read back".into(),
            },
        };
        Some(wrong)
    }

    fn walk(&mut self, j: &Json, at: &str) {
        match j {
            Json::Arr(xs) => {
                for (i, x) in xs.iter().enumerate() {
                    self.walk(x, &format!("{at}[{i}]"));
                }
            }
            Json::Obj(fields) => {
                self.node(j, at);
                for (k, v) in fields {
                    let at = format!("{at}.{k}");
                    match import_name(v) {
                        Some(_) if self.left_out.contains(&at) => {}
                        Some(name) => match k.as_str() {
                            "import" | "call" => {
                                let op = if k == "call" { field(j, "op") } else { Some(j) };
                                // A function type with no layout has no
                                // operation to import.
                                if let Some(sig) = op.and_then(core) {
                                    self.import(&at, name, true, sig);
                                }
                            }
                            _ => {
                                let guess = self.guess(j, k);
                                self.import(&at, name, false, guess).tag |= k == "tag";
                            }
                        },
                        None => self.walk(v, &at),
                    }
                }
            }
            _ => {}
        }
    }

    /// The names an object gives by its own fields.
    fn node(&mut self, j: &Json, at: &str) {
        let handle = |sig: &Sig| Sig {
            params: sig.params.iter().take(1).cloned().collect(),
            results: Vec::new(),
        };
        let member = (string(j, "key"), string(j, "role"), string(j, "symbol"));
        if let (Some(key), Some(role), Some(symbol)) = member {
            let import = role == "import";
            // The language declares a member by its symbol, which is its
            // key until it's mangled, or an export's is renamed.
            let read = match self.mangled {
                false => Some(symbol.to_string()),
                true => mangle::import_of(symbol).map(|(_, name)| name),
            };
            let wrong = match import {
                true if read.as_deref() == Some(key) => None,
                true => Some(format!("it reads back as {read:?}")),
                false => self.undeclared(key, symbol),
            };
            if let Some(wrong) = wrong {
                self.misnamed = Some(format!("the symbol `{symbol}` of `{key}` at {at}: {wrong}"));
            }
            match (import, field(j, "sig").and_then(core)) {
                (_, None) => {}
                (true, Some(sig)) => {
                    if let Some(module) = string(j, "module") {
                        self.import(at, (module, symbol), true, sig);
                    }
                }
                (false, Some(sig)) => self.export(at, key, Some(symbol), sig),
            }
            if let Some(sig) = field(j, "construct").and_then(core) {
                self.import(at, (protocol::NEW, key), true, sig).parts = true;
            }
        }
        let op = field(j, "op").and_then(core);
        let trampoline = (string(j, "trampoline"), string(j, "fn"), &op);
        if let (Some(name), Some(f), Some(sig)) = trampoline {
            self.export(at, &protocol::call_export(f), Some(name), sig.clone());
            if string(j, "provided") == Some("linear") {
                self.export(at, &protocol::drop_export(f), None, handle(sig));
            }
        }
        for import in gaps::unlinked(j) {
            self.left_out.push(format!("{at}.{import}"));
        }
        let exported = field(j, "export") == Some(&Json::Bool(true));
        if let (Some("class"), true, Some(path)) = (string(j, "kind"), exported, string(j, "path"))
        {
            if let Some(sig) = field(j, "box").and_then(core) {
                self.export(at, &protocol::drop_export(path), None, handle(&sig));
            }
        }
    }

    /// Takes the type the bridge reports for an import the JSON only
    /// names. False for any other error.
    fn learn(&mut self, e: &Error) -> bool {
        let Error::Import(m) = e else {
            return false;
        };
        let parts = m
            .rsplit_once(", the layout is ")
            .and_then(|(head, layout)| {
                let (what, declared) = head.rsplit_once(": the language declares ")?;
                Some((what, list(declared)?, list(layout)?))
            });
        let Some((what, declared, layout)) = parts else {
            return false;
        };
        let mangled = self.mangled;
        let untyped = |i: &&mut Import| !i.typed && i.what(mangled) == what;
        let Some(i) = self.imports.iter_mut().find(untyped) else {
            return false;
        };
        // The parameters are reported first. A report that reads as either
        // half is taken for them once: were it of the results, the next is
        // of the parameters alone.
        let params = match (declared == i.sig.params, declared == i.sig.results) {
            (true, false) => true,
            (false, true) => false,
            (true, true) => i.learned == 0,
            (false, false) => return false,
        };
        match params {
            true => i.sig.params = layout,
            false if i.tag => return false,
            false => i.sig.results = layout,
        }
        i.learned += 1;
        i.learned <= 4
    }

    /// The language module: the pass-through module of an empty IR, for
    /// its allocator and table, with the imports before it and the exports
    /// after.
    fn module(&self, profile: &Profile) -> Result<String, String> {
        let empty = Ir {
            lib: None,
            with: Vec::new(),
            items: Vec::new(),
        };
        let shell = lang::passthrough(&empty, profile, &[], false).map_err(|e| e.to_string())?;
        let (head, runtime) = shell
            .trim_end()
            .strip_suffix(')')
            .and_then(|s| s.split_once('\n'))
            .ok_or("the pass-through module has another shape")?;
        let mut types = Types::default();
        let (mut imports, mut funcs) = (String::new(), String::new());
        for i in &self.imports {
            let kind = if i.tag { "tag" } else { "func" };
            let _ = writeln!(
                imports,
                "  (import {} {} ({kind}{}))",
                wat_str(&i.module),
                wat_str(&i.name),
                types.sig(&i.sig)?
            );
        }
        for x in &self.exports {
            let _ = writeln!(
                funcs,
                "  (func (export {}){} unreachable)",
                wat_str(&x.name),
                types.sig(&x.sig)?
            );
        }
        let decls: String = types.0.iter().enumerate().fold(String::new(), |s, (i, d)| {
            format!("{s}  (type $d{i} {d})\n")
        });
        Ok(format!("{head}\n{decls}{imports}{runtime}\n{funcs})\n"))
    }
}

/// A parenthesized list of value types, as the bridge reports one.
fn list(s: &str) -> Option<Vec<String>> {
    let inner = s.strip_prefix('(')?.strip_suffix(')')?;
    let (mut out, mut depth, mut from) = (Vec::new(), 0, 0);
    for (i, c) in inner.char_indices() {
        match c {
            '(' => depth += 1,
            ')' => depth -= 1,
            ',' if depth == 0 => {
                out.push(inner[from..i].trim().to_string());
                from = i + 1;
            }
            _ => {}
        }
    }
    if !inner.is_empty() {
        out.push(inner[from..].trim().to_string());
    }
    Some(out)
}

fn wat_str(s: &str) -> String {
    let mut out = String::from("\"");
    for b in s.bytes() {
        match b {
            b'"' | b'\\' => {
                let _ = write!(out, "\\{}", b as char);
            }
            0x20..=0x7e => out.push(b as char),
            b => {
                let _ = write!(out, "\\{b:02x}");
            }
        }
    }
    out.push('"');
    out
}

enum Sexp {
    Atom(String),
    List(Vec<Sexp>),
}

fn sexp(chars: &mut Peekable<Chars<'_>>) -> Option<Sexp> {
    while chars.next_if(|c| c.is_whitespace()).is_some() {}
    if chars.next_if_eq(&'(').is_none() {
        let mut atom = String::new();
        while let Some(c) = chars.next_if(|c| !c.is_whitespace() && !"()".contains(*c)) {
            atom.push(c);
        }
        return (!atom.is_empty()).then_some(Sexp::Atom(atom));
    }
    let mut items = Vec::new();
    loop {
        while chars.next_if(|c| c.is_whitespace()).is_some() {}
        if chars.next_if_eq(&')').is_some() {
            return Some(Sexp::List(items));
        }
        items.push(sexp(chars)?);
    }
}

/// The GC definitions the module's types name, each a singleton rec group
/// declared after those it refers to, as the bridge reads them.
#[derive(Default)]
struct Types(Vec<String>);

impl Types {
    /// `x` with each definition written inline declared, and named.
    fn named(&mut self, x: &Sexp) -> String {
        let Sexp::List(items) = x else {
            let Sexp::Atom(atom) = x else { unreachable!() };
            return atom.clone();
        };
        let items: Vec<String> = items.iter().map(|x| self.named(x)).collect();
        let text = format!("({})", items.join(" "));
        if !matches!(items.first().map(String::as_str), Some("array" | "struct")) {
            return text;
        }
        let at = self.0.iter().position(|d| *d == text);
        let at = at.unwrap_or_else(|| {
            self.0.push(text);
            self.0.len() - 1
        });
        format!("$d{at}")
    }

    fn ty(&mut self, v: &str) -> Result<String, String> {
        let mut chars = v.chars().peekable();
        match sexp(&mut chars) {
            Some(x) if chars.peek().is_none() => Ok(self.named(&x)),
            _ => Err(format!("`{v}` isn't a value type")),
        }
    }

    fn sig(&mut self, sig: &Sig) -> Result<String, String> {
        let mut out = String::new();
        for (what, vs) in [("param", &sig.params), ("result", &sig.results)] {
            if !vs.is_empty() {
                let vs: Result<Vec<String>, String> = vs.iter().map(|v| self.ty(v)).collect();
                let _ = write!(out, " ({what} {})", vs?.join(" "));
            }
        }
        Ok(out)
    }
}

/// What an error of the bridge's is about, without the names in it, so
/// that failures of one kind report once.
fn about(e: &Error, profile: &Profile) -> String {
    match e {
        Error::Import(m) => {
            let module = m.strip_prefix("(\"").and_then(|m| m.split('"').next());
            let clause = m.rsplit_once("\"): ").map_or(m.as_str(), |(_, c)| c);
            let clause = match clause.starts_with("the language declares") {
                true => "the language declares another type than the layout's".into(),
                false => elided(clause),
            };
            format!("an import of `{}`: {clause}", module.unwrap_or("?"))
        }
        Error::Module(m) => match m.strip_prefix("it must export `") {
            Some(named) => {
                // The default is before its symbol, and is what any other
                // name is declared for.
                let name = named.split('`').next().unwrap_or(named);
                let of = profile.export_of(name).filter(|_| !named.contains("` (`"));
                let name = of.as_deref().unwrap_or(name);
                let group: Vec<&str> = name.split(':').take(2).collect();
                match name.starts_with(protocol::PREFIX) {
                    true => format!("it must export a `{}`", group.join(":")),
                    false => "it must export a key".into(),
                }
            }
            None => elided(m),
        },
        e => elided(&e.to_string()),
    }
}

fn names(src: &mut Source) -> Result<(), Failure> {
    link(src).map(|_| ())
}

/// How far the module of a generated IR's JSON got.
fn link(src: &mut Source) -> Result<Outcome, Failure> {
    let ir = match src.below(2) {
        0 => valid::ir(src),
        _ => shapes(src),
    };
    let profile = profile::profile(src);
    let input = case(&ir, &profile);
    stage(&input);
    if let Err(es) = validate(&ir) {
        let es: Vec<String> = es.iter().map(ToString::to_string).collect();
        return Err(Failure::new(
            format!("the generated IR is invalid\n{}", es.join("\n")),
            input,
        ));
    }
    links(&ir, &profile, &input)
}

fn links(ir: &Ir, profile: &Profile, input: &str) -> Result<Outcome, Failure> {
    let mut named = Named::of(profile);
    named.walk(&json::lower(ir, profile), "");
    named.rename(profile);
    named.bridge(ir, profile, input, "written from the lowered JSON")
}

/// Why a module doesn't link.
struct Unlinked {
    /// What is wrong, as an oracle reports it.
    message: String,
    /// The module, or the glue, that shows it.
    text: String,
}

impl Unlinked {
    fn new(message: String) -> Unlinked {
        Unlinked {
            message,
            text: String::new(),
        }
    }

    fn failure(self, input: &str) -> Failure {
        match self.text.is_empty() {
            true => Failure::new(self.message, input),
            false => Failure::new(self.message, format!("{input}\n{}", self.text)),
        }
    }
}

/// `m` with `…` for each name in backticks.
fn elided(m: &str) -> String {
    let mut out = String::new();
    for (i, part) in m.split('`').enumerate() {
        out.push_str(if i % 2 == 0 { part } else { "`…`" });
    }
    out
}

impl Named {
    /// The module of no name yet, for `profile`.
    pub(crate) fn of(profile: &Profile) -> Named {
        Named {
            single: profile.results == Results::Single,
            mangled: profile.mangle.is_some(),
            renames: profile.renames.clone(),
            ..Named::default()
        }
    }

    /// The names put together from their parts, as the profile has them
    /// (§12, §19). A name the JSON gives whole is the profile's already.
    fn rename(&mut self, profile: &Profile) {
        let mut misnamed = None;
        for i in self.imports.iter_mut().filter(|i| i.parts) {
            let (module, name) = (profile.name(&i.module).to_string(), i.name.clone());
            let to = profile.import(&module, &name);
            if self.mangled && mangle::import_of(&to.name) != Some((module, name)) {
                misnamed = Some(format!("{} doesn't read back", i.what(false)));
            }
            (i.module, i.name) = (to.module, to.name);
        }
        for x in self.exports.iter_mut().filter(|x| x.parts) {
            x.name = profile.export(&x.default);
        }
        self.misnamed = self.misnamed.take().or(misnamed);
    }

    /// An import of a member's `module`, typed `ty`.
    pub(crate) fn typed(&mut self, profile: &Profile, module: &str, name: &str, ty: &FuncType) {
        let list = |vs: &[ValType]| vs.iter().map(ToString::to_string).collect();
        let sig = Sig {
            params: list(&ty.params),
            results: list(&ty.results),
        };
        let module = profile.module(module);
        let to = profile.import(module, name);
        if self.mangled && mangle::import_of(&to.name) != Some((module.into(), name.into())) {
            self.misnamed = Some(format!("(\"{module}\", \"{name}\") doesn't read back"));
        }
        self.import("the member", (&to.module, &to.name), true, sig);
    }

    /// What is wrong with the first name that isn't the profile's (§19).
    /// Under `mangle = <module>` an import is a symbol: a C identifier, of
    /// the one module, that reads back as the name it is the symbol of. An
    /// export is its default's, as [`Named::undeclared`] has it.
    fn misdeclared(&self, profile: &Profile) -> Option<String> {
        let module = profile.mangle.as_deref().unwrap_or_default();
        for i in self.imports.iter().filter(|_| self.mangled) {
            let read = mangle::import_of(&i.name);
            let back = read
                .as_ref()
                .map(|(module, name)| mangle::import(module, name));
            let what = match (read, back) {
                _ if i.module != *module => format!("it isn't of `{module}`"),
                _ if !identifier(&i.name) => "it is no C identifier".into(),
                (Some(_), Some(back)) if back == i.name => continue,
                (Some((m, n)), _) => {
                    format!("it reads back as (\"{m}\", \"{n}\"), of another symbol")
                }
                _ => "it doesn't read back".into(),
            };
            return Some(format!(
                "(\"{}\", \"{}\") at {}: {what}",
                i.module, i.name, i.at
            ));
        }
        let wrong = |x: &Export| {
            let what = self.undeclared(&x.default, &x.name)?;
            let (name, default, at) = (&x.name, &x.default, &x.at);
            Some(format!(
                "the export `{name}` of `{default}` at {at}: {what}"
            ))
        };
        self.exports.iter().find_map(wrong)
    }

    /// The bridge of the module, `what` it is: a failure unless the bridge
    /// takes every name with its type, or stops at what it doesn't
    /// support or the profile doesn't carry.
    pub(crate) fn bridge(
        mut self,
        ir: &Ir,
        profile: &Profile,
        input: &str,
        what: &str,
    ) -> Result<Outcome, Failure> {
        self.link(ir, profile, what)
            .map_err(|unlinked| unlinked.failure(input))
    }

    /// [`Named::bridge`], with what didn't link apart from the input that
    /// shows it.
    fn link(&mut self, ir: &Ir, profile: &Profile, what: &str) -> Result<Outcome, Unlinked> {
        if let Some(clash) = &self.clash {
            let head = "the lowered JSON types a name two ways";
            return Err(Unlinked::new(format!("{head}\n\n{clash}")));
        }
        let misnamed = self.misnamed.clone().or_else(|| self.misdeclared(profile));
        if let Some(misnamed) = misnamed {
            let head = "a name isn't the profile's of what it names (§19)";
            return Err(Unlinked::new(format!("{head}\n\n{misnamed}")));
        }
        // Each round but the last takes half the type of an import that
        // is only named.
        for _ in 0..=4 * self.imports.len() {
            let text = self.module(profile).map_err(|e| {
                let head = format!("a language module {what} can't be");
                Unlinked::new(format!("{head}\n{e}"))
            })?;
            let language = wat::parse_str(&text).map_err(|e| {
                let head = format!("a language module {what} doesn't assemble");
                let mut unlinked = Unlinked::new(format!("{head}\n{e}"));
                unlinked.text = text.clone();
                unlinked
            })?;
            let e = match ts_gen_bridge::generate(ir, profile, &language) {
                Ok(bridge) => {
                    return match parses(&bridge.js) {
                        Ok(()) => Ok(Outcome::Generated),
                        Err(e) => {
                            let head = "the glue doesn't parse";
                            let mut unlinked = Unlinked::new(format!("{head}\n{e}"));
                            unlinked.text = bridge.js;
                            Err(unlinked)
                        }
                    }
                }
                Err(Error::Unsupported(m)) => {
                    return match unlisted(&m) {
                        None => Ok(Outcome::Unsupported(m)),
                        Some(wrong) => Err(Unlinked::new(wrong)),
                    }
                }
                Err(e) if limit(profile, &e.to_string()) => return Ok(Outcome::Limit),
                Err(Error::Module(m)) if self.imports_only && m.starts_with("it must export") => {
                    return Ok(Outcome::Generated)
                }
                Err(e) => e,
            };
            if !self.learn(&e) {
                let m = e.to_string();
                let named = |i: &&Import| m.contains(&i.what(self.mangled));
                let found = self.imports.iter().find(named);
                let at = match found {
                    Some(i) if i.typed => format!("\n\ntyped at {}", i.at),
                    Some(i) => format!("\n\nnamed at {}", i.at),
                    None => String::new(),
                };
                let about = about(&e, profile);
                let head = format!("the bridge refuses a language module {what}");
                return Err(Unlinked::new(format!("{head}\n{about}\n\n{m}{at}")));
            }
        }
        let head = "the bridge's type of an import doesn't settle";
        Err(Unlinked::new(head.into()))
    }
}

const FOO: &str = "Foo";

/// A small IR of the types whose operations are named for them (§13, §16,
/// §18): function types, futures and boxes under each empty, written
/// directly and through aliases, as what the language provides (an import's
/// parameter, an export's result) and as what JS does.
fn shapes(src: &mut Source) -> Ir {
    let mut g = Shapes { src, aliases: 0 };
    let mut items = vec![Decl::Class(Class {
        meta: Meta::default(),
        kind: ClassKind::Class,
        type_level: false,
        export: false,
        name: FOO.into(),
        tparams: Vec::new(),
        extends: Vec::new(),
        implements: Vec::new(),
        assoc: Vec::new(),
        members: Vec::new(),
    })];
    for _ in 0..g.src.count(3) {
        let ty = g.shape(2);
        g.aliases += 1;
        items.push(Decl::Alias(Alias {
            meta: Meta::default(),
            name: format!("A{}", g.aliases),
            tparams: Vec::new(),
            ty,
        }));
    }
    for i in 0..1 + g.src.count(2) {
        items.push(Decl::Member(g.member(format!("f{i}"), false)));
    }
    for i in 0..g.src.count(2) {
        items.push(Decl::Member(g.member(format!("x{i}"), true)));
    }
    Ir {
        lib: None,
        with: Vec::new(),
        items,
    }
}

struct Shapes<'s, 'a> {
    src: &'s mut Source<'a>,
    /// The aliases declared so far, which a type can name.
    aliases: usize,
}

impl Shapes<'_, '_> {
    /// `t`, or `t` under an empty. A `t` that isn't an alias has none of
    /// its own.
    fn empty(&mut self, t: Type) -> Type {
        let under = |t, null| Type::Nullable(Box::new(t), null);
        match self.src.below(4) {
            0 => t,
            1 => under(t, false),
            2 => under(t, true),
            _ => under(under(t, false), true),
        }
    }

    fn leaf(&mut self) -> Type {
        match self.src.below(6) {
            0 => Type::Scalar(Scalar::U8),
            1 => Type::Str,
            2 => Type::named([FOO]),
            3 => Type::StrBox,
            4 => Type::Any,
            _ => Type::Scalar(Scalar::F64),
        }
    }

    fn value(&mut self, depth: u32) -> Type {
        if depth == 0 || !self.src.chance(96) {
            let t = self.leaf();
            return self.empty(t);
        }
        self.shape(depth - 1)
    }

    fn function(&mut self, depth: u32) -> Type {
        let params = (0..self.src.count(2)).map(|_| self.value(depth)).collect();
        let result = match self.src.below(3) {
            0 => Type::Unit,
            _ => self.value(depth),
        };
        let throws = self.src.chance(48).then(Path::err);
        Type::Fn(Box::new(FnType {
            params,
            rest: false,
            result,
            throws,
        }))
    }

    fn shape(&mut self, depth: u32) -> Type {
        let t = match self.src.below(7) {
            0 | 1 => self.function(depth),
            2 => {
                let value = match self.src.below(4) {
                    0 => Type::Unit,
                    _ => self.value(depth),
                };
                Type::Future(Box::new(value), Path::err())
            }
            3 => match self.src.below(3) {
                0 => Type::StrBox,
                1 => Type::ScalarBox(Scalar::U8),
                _ => Type::ArrBox(Box::new(self.value(depth))),
            },
            4 => Type::Array(Box::new(self.value(depth))),
            5 if self.aliases > 0 => {
                Type::named([format!("A{}", 1 + self.src.below(self.aliases))])
            }
            _ => self.function(depth),
        };
        self.empty(t)
    }

    fn member(&mut self, name: String, export: bool) -> Member {
        let params = (0..self.src.count(2))
            .map(|i| Param {
                name: format!("p{i}"),
                ty: self.shape(2),
                once: false,
                unshared: false,
                rest: false,
                span: Span::default(),
            })
            .collect();
        let result = match self.src.below(3) {
            0 => Type::Unit,
            _ => self.shape(2),
        };
        Member {
            meta: Meta::default(),
            export,
            is_static: false,
            kind: MemberKind::Method(name),
            tparams: Vec::new(),
            params,
            result,
            throws: None,
        }
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use ts_gen_abi::text;

    use super::*;
    use crate::seed_bytes;

    /// Most modules link, so `names-link` checks the names and not the
    /// bridge's refusals.
    #[test]
    fn modules_link() {
        let mut generated = 0;
        for seed in 0..200 {
            let bytes = seed_bytes(seed);
            match link(&mut Source::new(&bytes)) {
                Ok(Outcome::Generated) => generated += 1,
                Ok(_) => {}
                Err(f) => panic!("names-link --seed {seed}\n{}", f.message),
            }
        }
        assert!(generated > 180, "{generated} of 200 linked");
    }

    /// Under `mangle`, an import that isn't a symbol of the profile's
    /// module, or is one the rule doesn't write, is told from one that is.
    /// An export is the name a `rename` gives its default, and no symbol
    /// of it or of that name, and any other is its default's symbol.
    #[test]
    fn symbols_are_checked() {
        let profile = Profile {
            mangle: Some("env".into()),
            renames: [("tw:free".into(), "__free".into())].into(),
            ..Profile::all_linear()
        };
        for (default, name, wrong) in [
            ("tw:free", "__free", None),
            (
                "tw:free",
                "twx__tw_3afree",
                Some("`rename` gives it `__free`"),
            ),
            (
                "tw:free",
                "twx___5f_5ffree",
                Some("`rename` gives it `__free`"),
            ),
            ("tw:realloc", "twx__tw_3arealloc", None),
            ("tw:realloc", "tw:realloc", Some("no C identifier")),
            ("tw:realloc", "__realloc", Some("doesn't read back")),
            ("tw:realloc", "twx__tw_3Arealloc", Some("doesn't read back")),
            (
                "tw:realloc",
                "twx__tw_3afree",
                Some("reads back as `tw:free`"),
            ),
            ("f(u8)", "twx__f_28u8_29", None),
        ] {
            let mut named = Named::of(&profile);
            named.export("here", default, Some(name), Sig::default());
            let found = named.misdeclared(&profile);
            match wrong {
                None => assert_eq!(found, None),
                Some(wrong) => assert!(found.is_some_and(|f| f.contains(wrong)), "{name}"),
            }
        }
        // With no `mangle`, the name a `rename` gives, or the default.
        let plain = Profile {
            mangle: None,
            ..profile.clone()
        };
        for (default, name, right) in [
            ("tw:free", "__free", true),
            ("tw:free", "tw:free", false),
            ("tw:realloc", "tw:realloc", true),
            ("tw:realloc", "twx__tw_3arealloc", false),
        ] {
            let mut named = Named::of(&plain);
            named.export("here", default, Some(name), Sig::default());
            assert_eq!(named.misdeclared(&plain).is_none(), right, "{name}");
        }
        for (module, name, wrong) in [
            ("env", "twi__tw_3acall__fn_28_29", None),
            (
                "tw:call",
                "twi__tw_3acall__fn_28_29",
                Some("isn't of `env`"),
            ),
            ("env", "fn()", Some("no C identifier")),
            ("env", "tw_3acall__fn_28_29", Some("doesn't read back")),
            ("env", "twi__tw_3Acall__fn_28_29", Some("doesn't read back")),
            (
                "env",
                "twi__tw_3acall___66n_28_29",
                Some("doesn't read back"),
            ),
        ] {
            let mut named = Named::of(&profile);
            named.import("here", (module, name), true, Sig::default());
            let found = named.misdeclared(&profile);
            match wrong {
                None => assert_eq!(found, None),
                Some(wrong) => assert!(found.is_some_and(|f| f.contains(wrong)), "{name}"),
            }
        }
    }

    fn empties(of: &str) -> &str {
        &of[of.trim_end_matches(['?', '!']).len()..]
    }

    /// The layout `j` as one of the types named for their operations: a
    /// function type by who provides it, its own empties and its
    /// result's, and a future or a box by its empties. `own` is the
    /// empties of a `T?!` (§9), which is laid out as an enum over its
    /// `T?`.
    fn shape(j: &Json, own: Option<&str>) -> Option<String> {
        let ty = string(j, "ty")?;
        match (string(j, "kind")?, string(j, "of")) {
            ("fn", _) => {
                let f = string(j, "fn")?;
                let by = match field(j, "provided") {
                    Some(Json::Null) => "JS's",
                    _ => "the language's",
                };
                let own = own.unwrap_or(if ty == f { "" } else { empties(ty) });
                let result = f
                    .rsplit_once("->")
                    .map_or("", |(_, result)| empties(result));
                Some(format!("{by} fn{own} -> {result}"))
            }
            ("host", Some(of @ ("future" | "box"))) => {
                Some(format!("{of}{}", own.unwrap_or(empties(ty))))
            }
            ("enum", _) if ty.ends_with("?!") => {
                let Json::Arr(arms) = field(field(j, "enum")?, "arms")? else {
                    return None;
                };
                let value = arms.iter().find_map(|a| match field(a, "payload")? {
                    Json::Arr(payload) => payload.first(),
                    _ => None,
                });
                shape(value?, Some("?!"))
            }
            _ => None,
        }
    }

    fn named(j: &Json, seen: &mut BTreeSet<String>) {
        match j {
            Json::Arr(xs) => xs.iter().for_each(|x| named(x, seen)),
            Json::Obj(fields) => {
                seen.extend(shape(j, None));
                fields.iter().for_each(|(_, v)| named(v, seen));
            }
            _ => {}
        }
    }

    /// The generator writes each function type the protocol could name
    /// apart: under each empty, with a result under each, provided by
    /// each side; and a future, a box and an alias under each empty.
    #[test]
    fn shapes_cover() {
        let (mut seen, mut aliased) = (BTreeSet::new(), BTreeSet::new());
        let each = ["", "?", "!", "?!"];
        for seed in 0..2000 {
            let bytes = seed_bytes(seed);
            let ir = shapes(&mut Source::new(&bytes));
            named(&json::lower(&ir, &Profile::all_linear()), &mut seen);
            for d in &ir.items {
                let Decl::Member(m) = d else { continue };
                for t in m.params.iter().map(|p| &p.ty).chain([&m.result]) {
                    let mut at = t;
                    while let Type::Nullable(inner, _) = at {
                        at = inner;
                    }
                    if matches!(at, Type::Named(r) if r.path.segments[0] != FOO) {
                        aliased.insert(empties(&text::print_type(t)).to_string());
                    }
                }
            }
        }
        let mut missing = Vec::new();
        for own in each {
            for by in ["JS's", "the language's"] {
                for result in each {
                    missing.push(format!("{by} fn{own} -> {result}"));
                }
            }
            missing.push(format!("future{own}"));
            missing.push(format!("box{own}"));
        }
        missing.retain(|m| !seen.contains(m));
        assert_eq!(missing, [""; 0]);
        assert_eq!(aliased.iter().collect::<Vec<_>>(), ["", "!", "?", "?!"]);
    }
}
