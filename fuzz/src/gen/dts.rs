//! Small `.d.ts` texts, over the declarations and types whose lowering
//! turns on `null` and `undefined` (IR.md §9, LOWERING.md), the tag that
//! says how a call fails: `@throws` (§16), and the readonly numeric
//! literals that are constants (§6, LOWERING.md, "Constants").
//!
//! This is the producer's input, and through it the Rust generator's, so
//! every text is one TypeScript accepts: a name is declared before it's
//! read, an alias names only the aliases before it, `void` and `never`
//! are results, and a type parameter is named only where it's in scope.
//! Names are numbered across the whole text, so a member is found by its
//! name alone.
//!
//! The keyed shapes (`K extends keyof M`, LOWERING.md, "Reach") are the
//! one place a declaration is read before it's written: a map is put
//! before what keys it or after, as TypeScript reads either. The erased
//! shapes name such a map where the IR states less than is written, in a
//! declaration that exists at runtime: the source names it a value, so
//! the map is one all the same. So it is where a name is read as the walk
//! of the source reads it alone: under a `keyof` in a mapped type's keys,
//! as an `infer` name past its true branch, as a function type's own
//! parameter, and as `this`. A generic TypeScript's lib has too is
//! declared again: a global interface that adds to the lib's where the
//! text is read beside one (LOWERING.md, "An interface the lib declares
//! too"), and one of the web platform's or of a namespace, which is the
//! text's own.

use std::fmt::{self, Write as _};

use crate::gaps;
use crate::source::Source;

/// A TypeScript type, as written.
#[derive(Clone, Debug, PartialEq)]
pub enum Ty {
    /// `string`, `any`, `null`: a keyword, or a type parameter.
    Word(&'static str),
    /// `"a"`.
    Lit(&'static str),
    /// A declared or lib name with its arguments: `A`, `Promise<A>`.
    Ref(String, Vec<Ty>),
    Union(Vec<Ty>),
    Array(Box<Ty>),
    Tuple(Vec<Ty>),
    Fn(Vec<Param>, Box<Ty>),
    /// `D["a"]`.
    Index(Box<Ty>, String),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Param {
    pub name: String,
    pub optional: bool,
    pub rest: bool,
    pub ty: Ty,
}

pub const NULL: Ty = Ty::Word("null");
pub const UNDEFINED: Ty = Ty::Word("undefined");

impl Ty {
    pub fn named(name: &str) -> Ty {
        Ty::Ref(name.to_string(), Vec::new())
    }

    pub fn apply(name: &str, arg: Ty) -> Ty {
        Ty::Ref(name.to_string(), vec![arg])
    }

    /// `self | empty | ...`, as one union.
    pub fn or(self, empties: &[Ty]) -> Ty {
        let mut arms = match self {
            Ty::Union(arms) => arms,
            t => vec![t],
        };
        arms.extend(empties.iter().cloned());
        Ty::Union(arms)
    }

    /// `null`, `undefined`, or a union of nothing else.
    pub fn is_empty(&self) -> bool {
        match self {
            Ty::Union(arms) => arms.iter().all(Ty::is_empty),
            t => *t == NULL || *t == UNDEFINED,
        }
    }

    /// `self` with `arg` for the type parameter `X`.
    pub(crate) fn subst(&self, arg: &Ty) -> Ty {
        let s = |t: &Ty| t.subst(arg);
        let list = |ts: &[Ty]| ts.iter().map(s).collect();
        match self {
            Ty::Word("X") => arg.clone(),
            Ty::Word(_) | Ty::Lit(_) => self.clone(),
            Ty::Ref(n, ts) => Ty::Ref(n.clone(), list(ts)),
            Ty::Union(ts) => Ty::Union(list(ts)),
            Ty::Tuple(ts) => Ty::Tuple(list(ts)),
            Ty::Array(t) => Ty::Array(Box::new(s(t))),
            Ty::Index(t, k) => Ty::Index(Box::new(s(t)), k.clone()),
            Ty::Fn(ps, r) => {
                let param = |p: &Param| Param {
                    ty: s(&p.ty),
                    ..p.clone()
                };
                Ty::Fn(ps.iter().map(param).collect(), Box::new(s(r)))
            }
        }
    }

    /// Visit `self` and every type inside it, outermost first.
    pub fn walk(&self, f: &mut impl FnMut(&Ty)) {
        f(self);
        match self {
            Ty::Ref(_, ts) | Ty::Union(ts) | Ty::Tuple(ts) => ts.iter().for_each(|t| t.walk(f)),
            Ty::Array(t) | Ty::Index(t, _) => t.walk(f),
            Ty::Fn(ps, r) => {
                ps.iter().for_each(|p| p.ty.walk(f));
                r.walk(f);
            }
            Ty::Word(_) | Ty::Lit(_) => {}
        }
    }

    pub fn any(&self, f: impl Fn(&Ty) -> bool) -> bool {
        let mut found = false;
        self.walk(&mut |t| found |= f(t));
        found
    }
}

fn list<T: fmt::Display>(xs: &[T]) -> String {
    let xs: Vec<String> = xs.iter().map(ToString::to_string).collect();
    xs.join(", ")
}

impl fmt::Display for Ty {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // A union's arm and an array's element bind tighter than `|` and `=>`.
        let operand = |t: &Ty| match t {
            Ty::Fn(..) | Ty::Union(_) => format!("({t})"),
            t => t.to_string(),
        };
        match self {
            Ty::Word(w) => f.write_str(w),
            Ty::Lit(l) => write!(f, "\"{l}\""),
            Ty::Ref(n, args) if args.is_empty() => f.write_str(n),
            Ty::Ref(n, args) => write!(f, "{n}<{}>", list(args)),
            Ty::Union(ts) => {
                let ts: Vec<String> = ts.iter().map(operand).collect();
                f.write_str(&ts.join(" | "))
            }
            Ty::Array(t) => write!(f, "{}[]", operand(t)),
            Ty::Tuple(ts) => write!(f, "[{}]", list(ts)),
            Ty::Fn(ps, r) => write!(f, "({}) => {r}", list(ps)),
            Ty::Index(t, k) => write!(f, "{t}[\"{k}\"]"),
        }
    }
}

impl fmt::Display for Param {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let rest = if self.rest { "..." } else { "" };
        let optional = if self.optional { "?" } else { "" };
        write!(f, "{rest}{}{optional}: {}", self.name, self.ty)
    }
}

/// Where a type stands.
#[derive(Clone, Copy, PartialEq)]
pub enum Pos {
    /// A parameter's type, a property's, or one inside another.
    Value,
    /// A result, or a `Promise`'s value: `void` and `never` too.
    Result,
}

/// Which stage a text is for.
#[derive(Clone, Copy, PartialEq)]
pub enum For {
    /// The producer, with `--strict-nullable` or without.
    Ir { strict: bool },
    /// The Rust generator, which lowers by default and reads the parse
    /// beside the IR.
    Rust,
}

const PRIMITIVES: &[&str] = &["string", "number", "boolean", "bigint"];

/// The last two aren't identifiers, however they're cased.
const LITERALS: &[&str] = &["a", "b", "c-d", "1x", "", "e:f/g", "h.i"];

/// A numeric literal, as a constant's type is written, with the scalars
/// that hold it exactly, which a `@tw-abi` tag can state of it.
pub const NUMBERS: &[(&str, &[&str])] = &[
    ("1", &["u8", "i8", "u16", "i32", "u53", "f16", "f32"]),
    ("0", &["u8", "u32", "i64"]),
    ("-1", &["i8", "i16", "i32", "i53", "f32"]),
    ("0.5", &["f16", "f32", "f64"]),
    ("-0.1", &["f64"]),
    ("0x8000", &["u16", "i32", "u32"]),
    ("4294967295", &["u32", "u64", "f64"]),
    ("4294967296", &["u53", "i64"]),
    ("9007199254740991", &["u53", "i53"]),
    ("1e3", &["u16", "f32"]),
    ("1e21", &["f64"]),
];

/// What a type's union holds, read through the aliases, utility types
/// and indexed accesses it names.
#[derive(Default)]
pub struct Arms {
    pub null: bool,
    pub undefined: bool,
    /// The arms that aren't an empty.
    pub values: Vec<Ty>,
}

impl Arms {
    /// One string literal, and no other value.
    pub fn literal(&self) -> bool {
        matches!(self.values.as_slice(), [Ty::Lit(_)])
    }

    /// `any` or `unknown`.
    pub fn top(&self) -> bool {
        self.values.iter().any(Arms::top_word)
    }

    pub(crate) fn top_word(t: &Ty) -> bool {
        matches!(t, Ty::Word("any" | "unknown"))
    }
}

pub(crate) struct Alias {
    pub(crate) name: String,
    generic: bool,
    pub(crate) body: Ty,
}

/// A type that holds no other.
#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Leaf {
    A,
    Primitive,
    /// `any` or `unknown`.
    Top,
    Null,
    Undefined,
    B,
    /// The type parameter in scope.
    Param,
    Literal,
    Object,
    Void,
    Never,
}

const LEAVES: [Leaf; 12] = [
    Leaf::A,
    Leaf::A,
    Leaf::Primitive,
    Leaf::Top,
    Leaf::Null,
    Leaf::Undefined,
    Leaf::B,
    Leaf::Param,
    Leaf::Literal,
    Leaf::Object,
    Leaf::Void,
    Leaf::Never,
];

struct Prop {
    name: String,
    optional: bool,
    ty: Ty,
}

struct Dict {
    name: String,
    props: Vec<Prop>,
}

/// The dictionary every text can name.
fn base_dict() -> Dict {
    let a = || Ty::named("A");
    let prop = |name: &str, optional, ty| Prop {
        name: name.into(),
        optional,
        ty,
    };
    Dict {
        name: "D".into(),
        props: vec![
            prop("a", false, a().or(&[NULL])),
            prop("b", true, a()),
            prop("c", true, a().or(&[NULL])),
            prop("d", false, Ty::Word("string")),
        ],
    }
}

const BASE: &[(&str, &str)] = &[
    ("B", "declare class B {}"),
    ("Holder", "declare class Holder<T> { value: T; }"),
    (
        "D",
        "interface D { a: A | null; b?: A; c?: A | null; d: string; }",
    ),
    ("Fault", "declare class Fault extends Error {}"),
];

/// What a `@throws` says, as the text after the tag on each of its
/// lines, in the forms LOWERING.md reads: `never`, a
/// builtin error, `Error`, a link, a class, a name nothing declares, a
/// union with `never`, several lines, and lines that name no type.
/// `Fault` is an error class a text declares. `A` isn't an error, and
/// stands for the class or interface a text declared last.
const FAILS: &[&[&str]] = &[
    &["{never}"],
    &["{TypeError}"],
    &["{Error}"],
    &["{@link Fault} when it fails"],
    &["{A}"],
    &["{Missing}"],
    &["{never | RangeError}"],
    &["{RangeError | Fault} on a bad offset", "{TypeError}"],
    &["{never}", "{string} a message"],
    &["when it fails"],
];

/// The types a member of `siblings` throws, or rejects with: each names
/// a class, and isn't `Error` alone, which CONVENTIONS.md leaves untyped.
const ERRORS: &[&str] = &[
    "TypeError",
    "Fault",
    "A",
    "Missing",
    "RangeError | Fault",
    "A | TypeError",
];

/// The members of `siblings` that are deprecated, each by its own doc
/// (LOWERING.md, "Deprecation"): with no note and with one of two lines,
/// a property, one overload of two, and a constant with a note and with
/// none.
const DEPRECATED: &[&str] = &[
    "/** @deprecated */ dep(): void;",
    "/**\n * @deprecated Use `dep`:\n *   it stays.\n */\ndep_n(): void;",
    "/** @deprecated */ dep_p: number;",
    "/** @deprecated */ dep_o(x: string): void;",
    "dep_o(x: number): void;",
    "/** @deprecated */ static readonly DEP_K: 1;",
    "/** @deprecated Use `FEAT_K`. */ static readonly DEP_KN: 2;",
];

/// The members of `siblings` with a feature, under their tags' lines
/// (LOWERING.md, "Features"): one, two with one stated again, a
/// property's and a constant's.
const FEATURED: &[(&[&str], &str)] = &[
    (&["@tw-feature f1"], "feat(): void;"),
    (
        &["@tw-feature f1", "@tw-feature f2", "@tw-feature f1"],
        "feat_two(): void;",
    ),
    (&["@tw-feature f2"], "feat_p: number;"),
    (
        &["@tw-feature f2", "@tw-feature f1"],
        "static readonly FEAT_K: 3;",
    ),
];

/// The features `featured` states, each a name `cargo` takes
/// (CONVENTIONS.md, "Features"), the first ones more often than the last.
const FEATURES: &[&str] = &[
    "kv",
    "r2",
    "d1",
    "web-socket",
    "v1.2",
    "x+y",
    "_z",
    "9p",
    "été",
];
const FEATURE_DRAWS: [usize; 17] = [0, 0, 0, 0, 1, 1, 1, 2, 2, 2, 3, 3, 4, 5, 6, 7, 8];

/// A doc comment of `lines`: on the member's line, or with a line for
/// each, as a block tag starts its line.
fn doc_comment(lines: &[String]) -> String {
    match lines {
        [] => String::new(),
        [line] => format!("/** {line} */ "),
        lines => format!("/**\n * {}\n */\n", lines.join("\n * ")),
    }
}

const DEPTH: u32 = 3;

pub struct Dts<'s, 'a> {
    pub src: &'s mut Source<'a>,
    pub target: For,
    /// Finished declarations, each after the aliases it names.
    items: Vec<String>,
    pub(crate) aliases: Vec<Alias>,
    /// The classes and interfaces declared so far, and whether each takes
    /// an argument.
    classes: Vec<(String, bool)>,
    /// The dictionaries declared so far, the base one first, which
    /// `Partial` and an indexed access read.
    dicts: Vec<Dict>,
    /// Inside the parameters of a member declared more than once.
    pub(crate) overloaded: bool,
    /// Writing a function type's parameters, or an optional method's.
    pub(crate) function: bool,
    /// Inside a tuple.
    pub(crate) tuple: bool,
    /// How many types the one being written is inside: an alias's body
    /// counts as one.
    pub(crate) inside: u32,
    /// Inside a function type that is inside another type.
    pub(crate) nested: bool,
    /// The `BASE` declarations a type names.
    base: [bool; BASE.len()],
    /// The text is one that is grown by a second part.
    pub(crate) grown: bool,
    /// The type parameter in scope.
    pub(crate) tparam: Option<&'static str>,
    /// The namespace being written, which qualifies its declarations.
    pub(crate) namespace: Option<String>,
    depth: u32,
    next: u32,
    /// The top-level classes and interfaces, which a later interface of
    /// the same name adds members to.
    owners: Vec<Owner>,
    /// How often of 256 a declaration or a member states a feature. With
    /// none `featured`'s shapes aren't written, and no text draws for
    /// them.
    features: u8,
    /// The doc comments of `A` and of each of `BASE`.
    base_docs: [String; BASE.len() + 1],
    /// The declarations that take no argument, and whether each is a
    /// class, which a later one extends.
    parents: Vec<(String, bool)>,
    /// The maps declared for a keyed shape, which a later one names too.
    maps: Vec<Keyed>,
    /// The maps an erased shape names, which are values for it.
    whole: Vec<String>,
    /// The generics of TypeScript's lib the text declares again, as
    /// global interfaces.
    reopened: Vec<&'static str>,
    /// Those of their blocks that add to a lib's declaration, each with
    /// the generic and the member it adds, and the maps named at one of
    /// them, which are values beside a lib.
    adding: Vec<(String, &'static str, String)>,
    merged: Vec<String>,
}

struct Owner {
    name: String,
    generic: bool,
    dictionary: bool,
    text: String,
}

/// A whole `.d.ts`.
pub fn file(src: &mut Source, target: For) -> String {
    reordered(src, target).text
}

/// A whole `.d.ts`, and what `lower-total` holds its IR to beside it.
pub struct Reordered {
    pub text: String,
    /// The same declarations in the reverse order, which TypeScript
    /// reads the same.
    pub reversed: String,
    /// The maps an erased shape names, each by its name: an `interface`
    /// of the IR, and no `type interface`, whatever else names it.
    pub whole: Vec<String>,
    /// What the text is beside a lib IR, where it adds to a generic of
    /// the lib's.
    pub beside: Option<Beside>,
}

/// A text with global interfaces that add to a generic of a lib's
/// (LOWERING.md, "An interface the lib declares too"), as it is read
/// beside a lib IR.
pub struct Beside {
    /// The text without those interfaces, which lowers to the same IR.
    pub unopened: String,
    /// The generic each is of, and the member it adds: left out, with a
    /// warning of the interface that names it.
    pub adds: Vec<(&'static str, String)>,
    /// The maps named at such a generic, which is the lib's: an
    /// `interface` of that IR.
    pub whole: Vec<String>,
}

/// A whole `.d.ts`, the same declarations in the reverse order, the maps
/// its erased shapes name, and what it is beside a lib.
pub fn reordered(src: &mut Source, target: For) -> Reordered {
    let mut g = Dts::new(src, target);
    for _ in 0..1 + g.src.count(4) {
        let d = g.decl();
        g.push(d);
    }
    let to = g.keyed(g.seen(0, [0; 3]), g.items.len());
    g.erased(0, to, 0, true);
    let (reversed, beside) = (g.reversed(), g.beside());
    let whole = std::mem::take(&mut g.whole);
    Reordered {
        text: g.finish(),
        reversed,
        whole,
        beside,
    }
}

/// A whole `.d.ts` that states features (LOWERING.md, "Features"): a
/// `@tw-feature` or two on a declaration, `A` and the base ones too, and
/// on a member, a class or an interface that extends one declared
/// before it, whose features its own then enables, and a result of
/// bytes, which several members read through one private helper. A
/// constant states them as a member does, and a `@deprecated` at times,
/// as does the object or the interface a static side's are of. It
/// draws for these, so it is not the text `file` writes of the same
/// bytes.
pub fn featured(src: &mut Source, target: For) -> String {
    let mut g = Dts::new(src, target);
    g.features = *g.src.pick(&[64, 32, 128, 224]);
    for i in 0..g.base_docs.len() {
        g.base_docs[i] = g.comment(Vec::new());
    }
    for _ in 0..1 + g.src.count(4) {
        let d = g.decl();
        g.push(d);
    }
    let to = g.keyed(g.seen(0, [0; 3]), g.items.len());
    g.erased(0, to, 0, true);
    g.finish()
}

/// A whole `.d.ts`, and the same with declarations added after it: more
/// of any kind, or, to `extend`, more members of a class or an interface
/// the first declares.
pub fn grown(src: &mut Source, target: For, extend: bool) -> (String, String) {
    let mut g = Dts::new(src, target);
    g.grown = true;
    for _ in 0..1 + g.src.count(3) {
        let d = g.decl();
        g.push(d);
    }
    let (mut base, seen) = (g.items.len(), g.seen(0, [0; 3]));
    for _ in 0..1 + g.src.count(2) {
        let d = match extend {
            true => g.extension(),
            false => g.decl(),
        };
        g.push(d);
    }
    // The keyed shapes of each part, drawn after both. The first is over
    // what it declares, and the second over the whole text, or over what
    // is added alone (`gaps::keys_its_own`).
    if !extend {
        let later = g.classes.split_off(seen.classes);
        base = g.keyed(seen, base);
        g.classes.extend(later);
        let added = [seen.dicts, seen.classes, g.maps.len()];
        let added = match gaps::keys_its_own() {
            true => Seen {
                bounded: false,
                ..g.seen(base, added)
            },
            false => g.seen(base, [0; 3]),
        };
        let (maps, to) = (g.maps.len(), g.keyed(added, g.items.len()));
        // The erased shapes of each part, drawn after those. The first
        // names a map and a class of the first, and the second any: a
        // map that was one alone is a value for it, which adds names and
        // takes none. What the second keys is what the keyed shapes of
        // its part do, and it bounds a type parameter where they do. It
        // declares a generic of the lib again where the first didn't.
        let (later, first) = (g.maps.split_off(maps), base);
        let classes = g.classes.split_off(seen.classes);
        base = g.erased(0, base, 0, true);
        g.maps.extend(later);
        g.classes.extend(classes);
        g.erased(base, to + base - first, added.keyed[2], added.bounded);
    }
    (g.text(base), g.text(g.items.len()))
}

impl<'s, 'a> Dts<'s, 'a> {
    pub fn new(src: &'s mut Source<'a>, target: For) -> Dts<'s, 'a> {
        Dts {
            src,
            target,
            items: Vec::new(),
            aliases: Vec::new(),
            classes: Vec::new(),
            dicts: vec![base_dict()],
            overloaded: false,
            function: false,
            tuple: false,
            inside: 0,
            nested: false,
            base: [false; BASE.len()],
            grown: false,
            tparam: None,
            namespace: None,
            depth: 0,
            next: 0,
            owners: Vec::new(),
            features: 0,
            base_docs: Default::default(),
            parents: Vec::new(),
            maps: Vec::new(),
            whole: Vec::new(),
            reopened: Vec::new(),
            adding: Vec::new(),
            merged: Vec::new(),
        }
    }

    /// Adds a declaration after the ones written so far.
    pub fn push(&mut self, decl: String) {
        if !decl.is_empty() {
            self.items.push(decl);
        }
    }

    /// The text: `A`, the base declarations it names, and its own.
    pub fn finish(self) -> String {
        self.text(self.items.len())
    }

    /// The text of the first `upto` declarations.
    fn text(&self, upto: usize) -> String {
        let mut out = self.head().concat();
        for item in &self.items[..upto] {
            let _ = writeln!(out, "{item}");
        }
        out
    }

    /// `A` and the base declarations the text names, a line each.
    fn head(&self) -> Vec<String> {
        let [a, docs @ ..] = &self.base_docs;
        let mut out = vec![format!("{a}declare class A {{}}\n")];
        for ((used, (_, decl)), doc) in self.base.iter().zip(BASE).zip(docs) {
            if *used {
                out.push(format!("{doc}{decl}\n"));
            }
        }
        out
    }

    /// What the text is beside a lib IR, if a block of it adds to a
    /// lib's declaration.
    fn beside(&self) -> Option<Beside> {
        let adds = |item: &&String| self.adding.iter().any(|(block, ..)| block == *item);
        let mut unopened = self.head().concat();
        for item in self.items.iter().filter(|item| !adds(item)) {
            let _ = writeln!(unopened, "{item}");
        }
        let added = |(_, lib, member): &(String, &'static str, String)| (*lib, member.clone());
        (!self.adding.is_empty()).then(|| Beside {
            unopened,
            adds: self.adding.iter().map(added).collect(),
            whole: self.merged.clone(),
        })
    }

    /// The text with its declarations in the reverse order, `A` last.
    fn reversed(&self) -> String {
        let mut out = String::new();
        for item in self.items.iter().rev() {
            let _ = writeln!(out, "{item}");
        }
        out.extend(self.head().into_iter().rev());
        out
    }

    fn own(&mut self, name: &str, generic: bool, dictionary: bool, text: &str) {
        if self.namespace.is_none() {
            self.owners.push(Owner {
                name: name.to_string(),
                generic,
                dictionary,
                text: text.to_string(),
            });
        }
    }

    /// `interface I1 { ... }` again, with one member more: a method, a
    /// property, or an overload of a method it has. A dictionary gets an
    /// optional property, which every value of it had.
    fn extension(&mut self) -> String {
        if self.owners.is_empty() {
            return self.decl();
        }
        let at = self.src.below(self.owners.len());
        let Owner {
            name,
            generic,
            dictionary,
            text,
        } = &self.owners[at];
        let (name, generic, dictionary) = (name.clone(), *generic, *dictionary);
        let methods: Vec<String> = text
            .lines()
            .filter_map(|l| {
                let l = l.trim_start();
                let name = l.bytes().take_while(u8::is_ascii_alphanumeric).count();
                (l.starts_with('m') && l[name..].starts_with('(')).then(|| l[..name].to_string())
            })
            .collect();
        let kind = if dictionary { 1 } else { self.src.below(3) };
        let member = self.scoped(generic.then_some("T"), |g| match kind {
            0 => g.method("", false, false),
            2 if !methods.is_empty() => {
                let name = g.src.pick(&methods).clone();
                g.overloaded = true;
                let signature = g.signature(false);
                g.overloaded = false;
                format!("{name}{signature};")
            }
            _ => {
                let name = g.member("p");
                let ty = g.ty(Pos::Value);
                format!("{name}?: {ty};")
            }
        });
        let tparams = if generic { "<T>" } else { "" };
        let mut out = format!("interface {name}{tparams} {{\n");
        for line in member.lines() {
            let _ = writeln!(out, "  {line}");
        }
        out.push('}');
        out
    }

    fn fresh(&mut self, prefix: &str) -> String {
        self.next += 1;
        format!("{prefix}{}", self.next)
    }

    /// A function's name, a member's or a variable's.
    fn member(&mut self, prefix: &str) -> String {
        gaps::member_name(self.fresh(prefix))
    }

    fn base(&mut self, name: &str) -> String {
        let i = BASE.iter().position(|(n, _)| *n == name).unwrap();
        self.base[i] = true;
        name.to_string()
    }

    /// `f` with `tparam` in scope, and no other.
    fn scoped<T>(&mut self, tparam: Option<&'static str>, f: impl FnOnce(&mut Self) -> T) -> T {
        let saved = std::mem::replace(&mut self.tparam, tparam);
        let out = f(self);
        self.tparam = saved;
        out
    }

    pub fn ty(&mut self, pos: Pos) -> Ty {
        if self.depth >= DEPTH {
            return self.leaf(pos);
        }
        self.depth += 1;
        let kind = self.src.below(20);
        // An empty is beside a type, and the rest are around one.
        let around = u32::from(kind > 7 && kind < 19);
        self.inside += around;
        let t = match kind {
            0..=3 => self.leaf(pos),
            4..=7 => self.nullable(pos),
            8 => Ty::Array(Box::new(self.ty(Pos::Value))),
            9 => {
                let name = *self.src.pick(&["Array", "ReadonlyArray"]);
                Ty::apply(name, self.ty(Pos::Value))
            }
            10 => {
                let outer = std::mem::replace(&mut self.tuple, true);
                let fields = (0..1 + self.src.below(3)).map(|_| self.ty(Pos::Value));
                let fields = fields.collect();
                self.tuple = outer;
                Ty::Tuple(fields)
            }
            11 => Ty::apply("Promise", self.ty(Pos::Result)),
            12 => {
                let name = *self.src.pick(&["Record", "Map"]);
                Ty::Ref(name.into(), vec![Ty::Word("string"), self.ty(Pos::Value)])
            }
            13 if !gaps::no_function(self) => self.function(),
            14 => self.class(),
            15 | 16 => self.alias(),
            17 if !gaps::no_utility(self) => self.utility(),
            18 => {
                let d = self.dict();
                let props = &self.dicts[d].props;
                let key = props[self.src.below(props.len())].name.clone();
                let t = Ty::Index(Box::new(Ty::named(&self.dicts[d].name)), key);
                match gaps::index_unread(self, &t) || gaps::no_index(self) {
                    true => Ty::named("A"),
                    false => t,
                }
            }
            _ if gaps::no_literals(self) => self.leaf(pos),
            _ => self.literals(),
        };
        self.inside -= around;
        self.depth -= 1;
        t
    }

    fn leaf(&mut self, pos: Pos) -> Ty {
        let leaf = LEAVES[self.src.below(LEAVES.len())];
        if gaps::leaf_unread(self, leaf) {
            return Ty::named("A");
        }
        match leaf {
            Leaf::A => Ty::named("A"),
            Leaf::Primitive => Ty::Word(self.src.pick(PRIMITIVES)),
            Leaf::Top => Ty::Word(self.src.pick(&["any", "unknown"])),
            Leaf::Null => NULL,
            Leaf::Undefined => UNDEFINED,
            Leaf::B => Ty::named(&self.base("B")),
            Leaf::Param => self.tparam.map_or(Ty::named("A"), Ty::Word),
            Leaf::Literal => Ty::Lit(self.src.pick(LITERALS)),
            Leaf::Object => Ty::Word("object"),
            Leaf::Void if pos == Pos::Result => Ty::Word("void"),
            Leaf::Never if pos == Pos::Result => Ty::Word("never"),
            Leaf::Void | Leaf::Never => Ty::named("A"),
        }
    }

    /// A type with `null`, `undefined` or both, after it or before.
    fn nullable(&mut self, pos: Pos) -> Ty {
        let inner = self.ty(pos);
        let empties: &[Ty] = match self.src.below(4) {
            0 => &[NULL],
            1 => &[UNDEFINED],
            2 => &[NULL, UNDEFINED],
            _ => &[UNDEFINED, NULL],
        };
        if gaps::takes_no_empty(self, &inner) {
            return inner;
        }
        if self.src.chance(32) {
            let mut arms = empties.to_vec();
            arms.push(inner);
            return Ty::Union(arms);
        }
        inner.or(empties)
    }

    fn literals(&mut self) -> Ty {
        let literals = LITERALS;
        let from = self.src.below(literals.len() - 1);
        let mut arms = vec![Ty::Lit(literals[from]), Ty::Lit(literals[from + 1])];
        let empties = self.src.below(4);
        match (gaps::literals_take_no_empty(self), empties) {
            (true, _) | (_, 0) => {}
            (_, 1) => arms.push(NULL),
            (_, 2) => arms.push(UNDEFINED),
            _ => arms.extend([NULL, UNDEFINED]),
        }
        Ty::Union(arms)
    }

    fn function(&mut self) -> Ty {
        let nested = std::mem::replace(&mut self.nested, self.inside > 1);
        let outer = std::mem::replace(&mut self.function, true);
        let params = self.params();
        self.function = outer;
        let result = self.ty(Pos::Result);
        self.nested = nested;
        Ty::Fn(params, Box::new(result))
    }

    /// Parameters: required ones, then optional ones, then a rest.
    pub fn params(&mut self) -> Vec<Param> {
        let mut optional = false;
        let mut out = Vec::new();
        for i in 0..self.src.count(3) {
            let required = gaps::required(self);
            optional |= self.src.chance(64) && !required;
            let ty = self.ty(Pos::Value);
            let ty = match gaps::param_unread(self, &ty) {
                true => Ty::named("A"),
                false => ty,
            };
            out.push(Param {
                name: format!("a{i}"),
                optional,
                rest: false,
                ty,
            });
        }
        let rest = !gaps::no_rest(self, &out);
        if self.src.chance(24) && rest {
            out.push(Param {
                name: "rest".into(),
                optional: false,
                rest: true,
                ty: Ty::Array(Box::new(self.ty(Pos::Value))),
            });
        }
        out
    }

    /// A reference to a class or an interface, with its argument.
    fn class(&mut self) -> Ty {
        let n = self.classes.len();
        let (name, generic) = match self.src.below(n + 1) {
            0 => (self.base("Holder"), true),
            i => self.classes[i - 1].clone(),
        };
        if gaps::own_class(self, &name) {
            return Ty::named("A");
        }
        if !generic {
            return Ty::named(&name);
        }
        Ty::apply(&name, self.ty(Pos::Value))
    }

    /// A reference to an alias: one made already, or a new one.
    fn alias(&mut self) -> Ty {
        let n = self.aliases.len();
        let i = match self.src.below(n + 1) {
            i if i < n => i,
            _ => self.declare_alias(),
        };
        if gaps::alias_unnamed(self, i) {
            return Ty::named("A");
        }
        let name = self.aliases[i].name.clone();
        if !self.aliases[i].generic {
            return Ty::named(&name);
        }
        let arg = self.ty(Pos::Value);
        match gaps::arg_unread(self, &arg) {
            true => Ty::apply(&name, Ty::named("A")),
            false => Ty::apply(&name, arg),
        }
    }

    /// `type T1 = ...;` or `type T1<X> = ...;`, over the aliases before
    /// it. Gives its index.
    pub fn declare_alias(&mut self) -> usize {
        let generic = self.src.chance(64);
        self.inside += 1;
        let body = self.scoped(generic.then_some("X"), |g| g.ty(Pos::Value));
        self.inside -= 1;
        let body = match gaps::body_unread(self, &body) {
            true => Ty::named("A"),
            false => body,
        };
        let generic = gaps::keeps_param(generic, &body);
        let name = self.fresh("T");
        let tparams = if generic { "<X>" } else { "" };
        let doc = self.comment(Vec::new());
        self.items
            .push(format!("{doc}type {name}{tparams} = {body};"));
        self.aliases.push(Alias {
            name,
            generic,
            body,
        });
        self.aliases.len() - 1
    }

    /// A dictionary's index: the base one, or one this text declares.
    fn dict(&mut self) -> usize {
        let i = self.src.below(self.dicts.len());
        if i == 0 {
            self.base("D");
        }
        i
    }

    /// What `t`'s union holds.
    pub fn arms(&self, t: &Ty) -> Arms {
        let mut out = Arms::default();
        self.add_arms(t, &mut out);
        out
    }

    fn add_arms(&self, t: &Ty, out: &mut Arms) {
        match t {
            Ty::Word("null") => out.null = true,
            Ty::Word("undefined" | "void") => out.undefined = true,
            Ty::Word("never") => {}
            Ty::Union(ts) => ts.iter().for_each(|t| self.add_arms(t, out)),
            Ty::Ref(name, args) => {
                let alias = self.aliases.iter().find(|a| a.name == *name);
                match (alias, name.as_str(), args.as_slice()) {
                    (Some(a), _, [arg]) => self.add_arms(&a.body.subst(arg), out),
                    (Some(a), _, _) => self.add_arms(&a.body, out),
                    (None, "NonNullable", [t]) => out.values.extend(self.arms(t).values),
                    (None, "Exclude", [t, empty]) => {
                        let inner = self.arms(t);
                        out.null |= inner.null && *empty != NULL;
                        out.undefined |= inner.undefined && *empty != UNDEFINED;
                        out.values.extend(inner.values);
                    }
                    _ => out.values.push(t.clone()),
                }
            }
            Ty::Index(base, key) => {
                let prop = self.dicts.iter().find_map(|d| {
                    let named = matches!(&**base, Ty::Ref(n, _) if *n == d.name);
                    d.props.iter().find(|p| named && p.name == *key)
                });
                match prop {
                    Some(p) => {
                        out.undefined |= p.optional;
                        self.add_arms(&p.ty, out);
                    }
                    None => out.values.push(t.clone()),
                }
            }
            t => out.values.push(t.clone()),
        }
    }

    fn utility(&mut self) -> Ty {
        let kind = self.src.below(4);
        if kind == 3 {
            let d = self.dict();
            return Ty::apply("Partial", Ty::named(&self.dicts[d].name));
        }
        let arg = self.ty(Pos::Value);
        match kind {
            0 => Ty::apply("NonNullable", arg),
            1 => Ty::Ref("Exclude".into(), vec![arg, NULL]),
            _ => Ty::Ref("Exclude".into(), vec![arg, UNDEFINED]),
        }
    }

    /// A member's doc comment, at times: `@tw-nullish`, or how it fails.
    fn doc(&mut self) -> String {
        // The tags are of half the draws `@tw-nullish` leaves.
        const NULLISH: usize = 256 - 16;
        match self.src.byte() as usize {
            draw if draw >= NULLISH => self.comment(vec!["@tw-nullish".into()]),
            draw => self.fails(draw.saturating_sub(NULLISH / 2)),
        }
    }

    /// `@throws`, absent or one of `FAILS` by `choice`: none for 0.
    fn fails(&mut self, choice: usize) -> String {
        let own = self.classes.last().map(|(name, _)| name.clone());
        let mut lines = Vec::new();
        let at = (choice % (FAILS.len() + 1)).checked_sub(1);
        for line in at.map_or(&[][..], |at| FAILS[at]) {
            if line.contains("Fault") {
                self.base("Fault");
            }
            let line = match &own {
                Some(own) => line.replace("{A}", &format!("{{{own}}}")),
                None => line.to_string(),
            };
            lines.push(format!("@throws {line}"));
        }
        self.comment(lines)
    }

    /// The doc comment of `lines` and, under `featured`, of the features
    /// its declaration or member states: none, one or two.
    fn comment(&mut self, mut lines: Vec<String>) -> String {
        if self.features > 0 && self.src.chance(self.features) {
            for _ in 0..1 + usize::from(self.src.chance(48)) {
                let name = FEATURES[*self.src.pick(&FEATURE_DRAWS)];
                lines.push(format!("@tw-feature {name}"));
            }
        }
        doc_comment(&lines)
    }

    /// ` extends P`, at times under `featured`: of `A`, or of a
    /// declaration before this one, a class's of a class.
    fn parent(&mut self, class: bool) -> String {
        if self.features == 0 || !self.src.chance(96) {
            return String::new();
        }
        let known = self.parents.iter().filter(|(_, c)| *c || !class);
        let known: Vec<&String> = known.map(|(name, _)| name).collect();
        match self.src.below(known.len() + 1) {
            0 => " extends A".into(),
            i => format!(" extends {}", known[i - 1]),
        }
    }

    /// A value in `0..n`, as `Source::below` gives it, and what its draw
    /// leaves over: a choice for what the value stands for, read from no
    /// other byte.
    fn below_and(&mut self, n: usize) -> (usize, usize) {
        let draw = self.src.byte() as usize;
        (draw % n, draw / n)
    }

    /// The name a declaration of this text is read by.
    fn qualified(&self, name: &str) -> String {
        match &self.namespace {
            Some(ns) => format!("{ns}.{name}"),
            None => name.to_string(),
        }
    }

    /// `declare`, at the top level.
    fn declare(&self) -> &'static str {
        match self.namespace {
            Some(_) => "",
            None => "declare ",
        }
    }

    fn decl(&mut self) -> String {
        let kinds = if self.namespace.is_some() { 5 } else { 8 };
        let (kind, spare) = self.below_and(kinds);
        match kind {
            0 => self.function_decl(later(spare)),
            1 => self.class_decl(),
            2 => self.interface_decl(),
            3 => self.var_decl(),
            4 => self.const_decl(),
            5 => self.namespace_decl(),
            6 => self.static_side(),
            _ => {
                self.declare_alias();
                String::new()
            }
        }
    }

    /// A numeric literal, and the doc comment before its declaration: at
    /// times the `@tw-abi` of a scalar that holds it and, under
    /// `featured`, a `@deprecated` and the features it states.
    fn number(&mut self) -> (&'static str, String) {
        let (literal, scalars) = *self.src.pick(NUMBERS);
        let mut lines = Vec::new();
        if self.src.chance(96) {
            lines.push(format!("@tw-abi {}", self.src.pick(scalars)));
        }
        if self.features > 0 && self.src.chance(64) {
            let noted = ["@deprecated", "@deprecated Use another."];
            lines.push(self.src.pick(&noted).to_string());
        }
        (literal, self.comment(lines))
    }

    /// `declare const k1: 3;`: a constant of the top level, or of the
    /// namespace being written.
    fn const_decl(&mut self) -> String {
        let name = self.member("k");
        let (literal, tag) = self.number();
        format!("{tag}{}const {name}: {literal};", self.declare())
    }

    /// `static readonly k1: 4;`: a constant of a class.
    fn static_constant(&mut self) -> String {
        let name = self.member("k");
        let (literal, tag) = self.number();
        format!("{tag}static readonly {name}: {literal};")
    }

    /// An interface and the `declare var` of its constructor, as
    /// `lib.dom.d.ts` writes a class: each constant is on the variable,
    /// and at times on the interface too, as a WebIDL constant is. Or
    /// the variable alone, an object of constants. Under `featured` the
    /// interface, or the object, states features as a declaration does.
    fn static_side(&mut self) -> String {
        let object = self.src.chance(64);
        let name = self.fresh(if object { "O" } else { "I" });
        let (mut instance, mut statics) = (String::new(), String::new());
        for _ in 0..1 + self.src.count(3) {
            let constant = self.member("k");
            let (literal, tag) = self.number();
            if self.src.flip() {
                let _ = writeln!(instance, "  readonly {constant}: {literal};");
            }
            for line in format!("{tag}readonly {constant}: {literal};").lines() {
                let _ = writeln!(statics, "  {line}");
            }
        }
        let doc = self.comment(Vec::new());
        if object {
            return format!("{doc}declare var {name}: {{\n{statics}}};");
        }
        self.classes.push((name.clone(), false));
        format!(
            "{doc}interface {name} {{\n{instance}}}\ndeclare var {name}: {{\n  prototype: {name};\n  new (): {name};\n{statics}}};"
        )
    }

    /// `declare function f1(...): T;`, once per overload, of a `Promise`
    /// if `later`.
    fn function_decl(&mut self, later: bool) -> String {
        let name = self.member("f");
        let generic = self.src.chance(32);
        let mut out = String::new();
        let overloads = 1 + usize::from(self.src.chance(48));
        for _ in 0..overloads {
            self.overloaded = overloads > 1;
            let sig = self.scoped(generic.then_some("U"), |g| g.signature(later));
            self.overloaded = false;
            let (doc, declare) = (self.doc(), self.declare());
            let tparams = if generic { "<U>" } else { "" };
            let _ = writeln!(out, "{doc}{declare}function {name}{tparams}{sig};");
        }
        out.trim_end().to_string()
    }

    /// `(a0: T, a1?: U): R`, or `(a0: T, a1?: U): Promise<R>` if `later`.
    fn signature(&mut self, later: bool) -> String {
        let params = self.params();
        let result = match later {
            true => {
                self.depth += 1;
                self.inside += 1;
                let value = self.ty(Pos::Result);
                self.inside -= 1;
                self.depth -= 1;
                Ty::apply("Promise", value)
            }
            // Bytes, which Rust reads through a private helper.
            false if self.features > 0 && !self.function && self.src.chance(40) => {
                Ty::named("ArrayBuffer").or(&[Ty::named("ArrayBufferView")])
            }
            false => self.ty(Pos::Result),
        };
        format!("({}): {result}", list(&params))
    }

    fn var_decl(&mut self) -> String {
        let name = self.member("v");
        let kind = *self.src.pick(&["var", "let", "const"]);
        let ty = self.ty(Pos::Value);
        format!("{}{}{kind} {name}: {ty};", self.doc(), self.declare())
    }

    fn namespace_decl(&mut self) -> String {
        let name = self.fresh("N");
        let doc = self.comment(Vec::new());
        self.namespace = Some(name.clone());
        let mut out = format!("{doc}declare namespace {name} {{\n");
        for _ in 0..1 + self.src.count(3) {
            for line in self.decl().lines() {
                let _ = writeln!(out, "  {line}");
            }
        }
        self.namespace = None;
        out.push('}');
        out
    }

    fn class_decl(&mut self) -> String {
        let name = self.fresh("C");
        let generic = self.src.chance(64);
        let (doc, parent) = (self.comment(Vec::new()), self.parent(true));
        self.classes.push((self.qualified(&name), generic));
        let tparams = if generic { "<T>" } else { "" };
        let declare = self.declare();
        let mut out = format!("{doc}{declare}class {name}{tparams}{parent} {{\n");
        for _ in 0..self.src.count(5) {
            let (kind, spare) = self.below_and(9);
            // A static member is outside the class's type parameter.
            let is_static = matches!(kind, 3 | 4 | 8);
            let tparam = (generic && !is_static).then_some("T");
            let member = self.scoped(tparam, |g| match kind {
                0 => g.method("", false, later(spare)),
                1 => g.property("").1,
                2 => g.constructor(spare),
                3 => g.method("static ", false, later(spare)),
                4 => g.property("static ").1,
                5 => g.accessors(spare),
                6 => g.overloads(spare),
                7 => g.method("", true, later(spare)),
                _ => g.static_constant(),
            });
            for line in member.lines() {
                let _ = writeln!(out, "  {line}");
            }
        }
        out.push('}');
        self.own(&name, generic, false, &out);
        if !generic {
            self.parents.push((self.qualified(&name), true));
        }
        out
    }

    /// An interface: a dictionary, of properties alone, or class-like.
    fn interface_decl(&mut self) -> String {
        let name = self.fresh("I");
        let dictionary = !self.src.chance(96);
        let generic = !dictionary && self.src.chance(64);
        let (doc, parent) = (self.comment(Vec::new()), self.parent(false));
        self.classes.push((self.qualified(&name), generic));
        let tparams = if generic { "<T>" } else { "" };
        let mut out = format!("{doc}interface {name}{tparams}{parent} {{\n");
        let mut props = Vec::new();
        // A method makes it class-like; an optional one is a property.
        let mut called = false;
        for _ in 0..self.src.count(5) {
            let (kind, spare) = match dictionary {
                true => (0, 0),
                false => self.below_and(4),
            };
            called |= matches!(kind, 1 | 3);
            let member = self.scoped(generic.then_some("T"), |g| match kind {
                0 => {
                    let (prop, text) = g.property("");
                    props.push(prop);
                    text
                }
                1 => g.method("", false, later(spare)),
                2 => g.method("", true, later(spare)),
                _ => g.overloads(spare),
            });
            for line in member.lines() {
                let _ = writeln!(out, "  {line}");
            }
        }
        out.push('}');
        self.own(&name, generic, !called, &out);
        if !generic {
            self.parents.push((self.qualified(&name), false));
        }
        if dictionary && !props.is_empty() {
            let name = self.qualified(&name);
            self.dicts.push(Dict { name, props });
        }
        out
    }

    /// `m1(...): T;`, or `m1?(...): T;`, of a `Promise` if `later`.
    fn method(&mut self, modifiers: &str, optional: bool, later: bool) -> String {
        let name = self.member("m");
        // An optional method is a property of a function type.
        let outer = std::mem::replace(&mut self.function, optional);
        let signature = self.signature(later);
        self.function = outer;
        let optional = if optional { "?" } else { "" };
        format!("{}{modifiers}{name}{optional}{signature};", self.doc())
    }

    /// One method declared twice, the first with the tags `spare`
    /// chooses.
    fn overloads(&mut self, spare: usize) -> String {
        let name = self.member("m");
        self.overloaded = true;
        let (first, second) = (self.signature(false), self.signature(false));
        self.overloaded = false;
        let doc = self.spare_fails(spare);
        format!("{doc}{name}{first};\n{name}{second};")
    }

    /// A class can have several, which are overloads.
    fn constructor(&mut self, spare: usize) -> String {
        self.overloaded = true;
        let params = self.params();
        self.overloaded = false;
        format!("{}constructor({});", self.spare_fails(spare), list(&params))
    }

    /// The tags of a member with no draw for its doc comment, by what
    /// the draw of its kind leaves over: none for half.
    fn spare_fails(&mut self, spare: usize) -> String {
        self.fails((spare % 32).saturating_sub(16))
    }

    /// A property, and its text.
    fn property(&mut self, modifiers: &str) -> (Prop, String) {
        let name = self.member("p");
        let readonly = if self.src.chance(64) { "readonly " } else { "" };
        let optional = self.src.chance(64);
        let mark = if optional { "?" } else { "" };
        let ty = self.ty(Pos::Value);
        let doc = self.doc();
        let text = format!("{doc}{modifiers}{readonly}{name}{mark}: {ty};");
        let prop = Prop { name, optional, ty };
        (prop, text)
    }

    /// `get p1(): T; set p1(value: T);`. The setter takes what the
    /// getter gives, or that and an empty.
    fn accessors(&mut self, spare: usize) -> String {
        let name = self.member("p");
        let get = self.ty(Pos::Value);
        let plain = gaps::setter_takes_no_empty(self, &get);
        let set = match self.src.below(3) {
            0 => get.clone(),
            _ if plain => get.clone(),
            1 => get.clone().or(&[NULL]),
            _ => get.clone().or(&[UNDEFINED]),
        };
        let doc = self.spare_fails(spare);
        format!("{doc}get {name}(): {get};\nset {name}(value: {set});")
    }
}

/// What of a text a keyed shape may name, and where its declarations go.
#[derive(Clone, Copy)]
struct Seen {
    /// The first declaration it is put after.
    from: usize,
    /// How many of the text's dictionaries and classes it names.
    dicts: usize,
    classes: usize,
    /// The first dictionary, class and map of this section's that it
    /// keys. What is before them it names as a value alone.
    keyed: [usize; 3],
    /// Whether a generic's type parameter has a bound.
    bounded: bool,
}

/// A map, as the type a `keyof` and an index read.
#[derive(Clone)]
pub(crate) struct Keyed {
    ty: String,
    /// Its properties, its parents' too, each as whether it's optional
    /// and its type: those of a dictionary or of a map declared for a
    /// keyed shape. A type parameter has none, and a class's aren't
    /// known.
    pub(crate) props: Option<Vec<(bool, Ty)>>,
    /// Those properties as they are declared, which a class that
    /// implements the map declares again.
    declared: Vec<String>,
}

impl Keyed {
    /// A generic's type parameter, or a generic at it.
    fn open(ty: String) -> Keyed {
        Keyed {
            ty,
            props: Some(Vec::new()),
            declared: Vec::new(),
        }
    }
}

/// A generic's type parameter that its members key, with its bound: an
/// open map of any value, of `A`, or none, under which the producer reads
/// no key.
const BOUNDS: &[&str] = &[
    "M extends Record<string, any>",
    "M extends Record<string, A>",
    "M",
];

/// `head { members }`, each member's lines indented.
fn block(head: String, members: &[String]) -> String {
    let mut out = format!("{head} {{\n");
    for line in members.iter().flat_map(|m| m.lines()) {
        let _ = writeln!(out, "  {line}");
    }
    out.push('}');
    out
}

/// The keyed shapes (LOWERING.md, "Type parameters" and "Reach"): a type
/// parameter `K extends keyof M`, and `M[K]` where a value of the map's
/// crosses. They are drawn after everything else a text has and declare
/// names of their own, so the rest of the text is what its bytes wrote
/// before, with these among it.
impl Dts<'_, '_> {
    /// What the text declares so far, for the shapes put from `from` on,
    /// which key what is declared from `keyed` on.
    fn seen(&self, from: usize, keyed: [usize; 3]) -> Seen {
        Seen {
            from,
            dicts: self.dicts.len(),
            classes: self.classes.len(),
            keyed,
            bounded: true,
        }
    }

    /// Up to three keyed shapes, each of its declarations put somewhere
    /// among those of `seen.from..to`: a map before what keys it or after,
    /// and a generic before one that names it or after. Gives `to`, past
    /// what was put.
    fn keyed(&mut self, seen: Seen, mut to: usize) -> usize {
        for _ in 0..self.src.count(3) {
            let mut out = Vec::new();
            match self.src.below(4) {
                0 => self.keyed_function(seen, &mut out),
                1 => self.keyed_owner(seen, &mut out),
                2 => self.keyed_generic(seen, &mut out),
                _ => self.keyed_cycle(seen, &mut out),
            }
            for decl in out {
                let at = to - self.src.below(to - seen.from + 1);
                self.items.insert(at, decl);
                to += 1;
            }
        }
        to
    }

    /// A map: one declared for this, alone or extending another, one a
    /// shape before this declared, or a dictionary, a class or an
    /// interface of the text, which its other declarations name as a
    /// value or don't.
    fn map(&mut self, seen: Seen, out: &mut Vec<String>) -> Keyed {
        let [_, classes, maps] = seen.keyed;
        match self.src.below(8) {
            2 | 3 => self.dictionary(seen, out),
            4 if maps < self.maps.len() => {
                self.maps[maps + self.src.below(self.maps.len() - maps)].clone()
            }
            5 => {
                let parent = match self.src.below(3) {
                    1 => self.dictionary(seen, out),
                    2 if maps < self.maps.len() => {
                        self.maps[maps + self.src.below(self.maps.len() - maps)].clone()
                    }
                    _ => self.declare_map(seen, out, None),
                };
                self.declare_map(seen, out, Some(parent))
            }
            6 if classes < seen.classes => {
                let at = classes + self.src.below(seen.classes - classes);
                let (name, generic) = self.classes[at].clone();
                let ty = match generic {
                    true => format!("{name}<A>"),
                    false => name,
                };
                Keyed {
                    ty,
                    props: None,
                    declared: Vec::new(),
                }
            }
            _ => self.declare_map(seen, out, None),
        }
    }

    /// A dictionary the text declares, the base one too, as a map.
    fn dictionary(&mut self, seen: Seen, out: &mut Vec<String>) -> Keyed {
        let [dicts, ..] = seen.keyed;
        if dicts >= seen.dicts {
            return self.declare_map(seen, out, None);
        }
        let i = dicts + self.src.below(seen.dicts - dicts);
        if i == 0 {
            self.base("D");
        }
        let props = &self.dicts[i].props;
        let declared = |p: &Prop| {
            let mark = if p.optional { "?" } else { "" };
            format!("{}{mark}: {};", p.name, p.ty)
        };
        Keyed {
            ty: self.dicts[i].name.clone(),
            props: Some(props.iter().map(|p| (p.optional, p.ty.clone())).collect()),
            declared: props.iter().map(declared).collect(),
        }
    }

    /// `interface Km1 { e2: A; }`, `interface Km1 extends P { .. }`, or
    /// `type Km1 = { .. };`, an alias the producer reads as an interface:
    /// a map nothing else of the text names. Its properties have names of
    /// their own, so one that extends another redeclares none.
    fn declare_map(&mut self, seen: Seen, out: &mut Vec<String>, parent: Option<Keyed>) -> Keyed {
        let parent = parent.filter(|p| !gaps::parent_unread(self, p));
        let name = self.fresh("Km");
        let inherited = parent.as_ref().and_then(|p| p.props.clone());
        let mut props = inherited.unwrap_or_default();
        let mut own = Vec::new();
        for _ in 0..1 + self.src.count(2) {
            let prop = self.fresh("e");
            // One that is no identifier, which a key's variant is named for.
            let prop = match self.src.chance(24) {
                true => format!("\"{prop}-x\""),
                false => prop,
            };
            let optional = self.src.chance(40);
            let ty = self.map_value(seen);
            let mark = if optional { "?" } else { "" };
            own.push(format!("{prop}{mark}: {ty};"));
            props.push((optional, ty));
        }
        let inherited = parent.as_ref().map(|p| p.declared.clone());
        let mut declared = inherited.unwrap_or_default();
        declared.extend(own.iter().cloned());
        let (doc, own) = (self.comment(Vec::new()), own.join(" "));
        out.push(match parent {
            Some(parent) => {
                format!("{doc}interface {name} extends {} {{ {own} }}", parent.ty)
            }
            None if self.src.chance(48) => format!("{doc}type {name} = {{ {own} }};"),
            None => format!("{doc}interface {name} {{ {own} }}"),
        });
        self.maps.push(Keyed {
            ty: name,
            props: Some(props),
            declared,
        });
        self.maps.last().unwrap().clone()
    }

    /// The type of a map's property: what an index of the map reads.
    fn map_value(&mut self, seen: Seen) -> Ty {
        let a = || Ty::named("A");
        match self.src.below(10) {
            2 => Ty::Word(self.src.pick(PRIMITIVES)),
            3 => Ty::named(&self.base("B")),
            4 => a().or(&[NULL]),
            5 => a().or(&[UNDEFINED]),
            6 => Ty::apply(&self.base("Holder"), a()),
            // A dictionary of the text, which is a value where the map is
            // indexed.
            7 => {
                let i = self.src.below(seen.dicts);
                if i == 0 {
                    self.base("D");
                }
                Ty::named(&self.dicts[i].name)
            }
            8 => {
                let param = Param {
                    name: "a".into(),
                    optional: false,
                    rest: false,
                    ty: a(),
                };
                Ty::Fn(vec![param], Box::new(Ty::Word("void")))
            }
            9 => Ty::Word("any"),
            _ => a(),
        }
    }

    /// `<K extends keyof M>(key: K): void`, and what reads `M[K]`: a
    /// callback's parameter, a parameter, an optional one at times, and
    /// the result, each or none.
    fn keyed_signature(&mut self, map: &Keyed) -> String {
        let reads = self.src.below(8);
        let reads = match gaps::lookup_unread(self, map) {
            true => 0,
            false => reads,
        };
        let lookup = format!("{}[K]", map.ty);
        let mut params = vec!["key: K".to_string()];
        if reads & 2 != 0 {
            params.push(format!("cb: (e: {lookup}) => void"));
        }
        let (plain, optional) = (self.src.below(16), self.src.chance(48));
        if reads & 1 != 0 && !gaps::lookup_unbound(self, map) {
            let optional = if optional { "?" } else { "" };
            params.push(format!("value{optional}: {lookup}"));
        }
        let result = match (reads & 4 != 0, plain) {
            (false, plain) => ["void", "boolean"][plain % 2].to_string(),
            (true, 13) => format!("Promise<{lookup}>"),
            (true, 14) => format!("{lookup} | undefined"),
            (true, 15) => format!("{lookup}[]"),
            (true, _) => lookup,
        };
        let params = params.join(", ");
        format!("<K extends keyof {}>({params}): {result}", map.ty)
    }

    /// At times, a variable of `map`'s type: the map is a value too.
    fn valued(&mut self, map: &Keyed, out: &mut Vec<String>) {
        if self.src.chance(48) {
            let name = self.member("w");
            out.push(format!("declare var {name}: {};", map.ty));
        }
    }

    /// `declare function g1<K extends keyof M>(key: K): M[K];`.
    fn keyed_function(&mut self, seen: Seen, out: &mut Vec<String>) {
        let map = self.map(seen, out);
        let name = self.member("g");
        let signature = self.keyed_signature(&map);
        out.push(format!("{}declare function {name}{signature};", self.doc()));
        self.valued(&map, out);
    }

    /// A class or an interface whose methods are keyed. An interface is
    /// no root, so nothing reaches its maps unless a variable is of it.
    fn keyed_owner(&mut self, seen: Seen, out: &mut Vec<String>) {
        let class = self.src.flip();
        let name = self.fresh(if class { "Kc" } else { "Ki" });
        let mut members = Vec::new();
        for _ in 0..1 + self.src.count(2) {
            let map = self.map(seen, out);
            let modifiers = match class && self.src.chance(32) {
                true => "static ",
                false => "",
            };
            let method = self.member("n");
            let signature = self.keyed_signature(&map);
            members.push(format!("{}{modifiers}{method}{signature};", self.doc()));
            self.valued(&map, out);
        }
        let doc = self.comment(Vec::new());
        let head = if class { "declare class" } else { "interface" };
        out.push(block(format!("{doc}{head} {name}"), &members));
        if !class && self.src.flip() {
            let variable = self.member("w");
            out.push(format!("declare var {variable}: {name};"));
        }
    }

    /// The members of a generic over `M` that key it, hold it or name
    /// `others`, the generics of its cycle, at it: each a property of
    /// `G<M>`, or a method keyed by `G<M>`'s members.
    fn generic_members(&mut self, others: &[String]) -> Vec<String> {
        let own = Keyed::open("M".into());
        let mut members = Vec::new();
        for _ in 0..self.src.count(3) {
            let other = match others.is_empty() {
                true => own.clone(),
                false => Keyed::open(format!("{}<M>", self.src.pick(others))),
            };
            let name = self.member("q");
            members.push(match self.src.below(5) {
                0 | 1 => format!("{}{name}{};", self.doc(), self.keyed_signature(&own)),
                2 => format!("{}{name}{};", self.doc(), self.keyed_signature(&other)),
                3 => format!("{name}: {};", other.ty),
                // A parameter a member holds is a value.
                _ => format!("{name}: M;"),
            });
        }
        members
    }

    /// A generic's type parameter, with its bound.
    fn bound(&mut self, seen: Seen) -> &'static str {
        let bound = *self.src.pick(BOUNDS);
        match seen.bounded {
            true => bound,
            false => "M",
        }
    }

    /// A generic class or interface whose type parameter its methods
    /// key, and what names it at a map.
    fn keyed_generic(&mut self, seen: Seen, out: &mut Vec<String>) {
        let class = self.src.flip();
        let name = self.fresh("Kt");
        let bound = self.bound(seen);
        let method = self.member("q");
        let signature = self.keyed_signature(&Keyed::open("M".into()));
        let mut members = vec![format!("{}{method}{signature};", self.doc())];
        // It names itself, at times.
        let others = match self.src.chance(64) {
            true => vec![name.clone()],
            false => Vec::new(),
        };
        members.extend(self.generic_members(&others));
        let doc = self.comment(Vec::new());
        let head = if class { "declare class" } else { "interface" };
        out.push(block(format!("{doc}{head} {name}<{bound}>"), &members));
        self.applied(&name, class, seen, out);
    }

    /// A cycle of one to three generics, each a class or an interface
    /// with a property of the next at its own parameter, and members
    /// that key the parameter or another of the cycle at it.
    fn keyed_cycle(&mut self, seen: Seen, out: &mut Vec<String>) {
        let n = 1 + self.src.below(3);
        let bound = self.bound(seen);
        let classes: Vec<bool> = (0..n).map(|_| self.src.chance(64)).collect();
        let names: Vec<String> = (0..n).map(|_| self.fresh("Kg")).collect();
        for i in 0..n {
            let link = self.member("q");
            let mut members = vec![format!("{link}: {}<M>;", names[(i + 1) % n])];
            members.extend(self.generic_members(&names));
            let doc = self.comment(Vec::new());
            let head = if classes[i] {
                "declare class"
            } else {
                "interface"
            };
            out.push(block(
                format!("{doc}{head} {}<{bound}>", names[i]),
                &members,
            ));
        }
        let i = self.src.below(n);
        self.applied(&names[i], classes[i], seen, out);
    }

    /// What names `generic` at a map, up to twice, or nothing: a
    /// variable of it, a declaration that extends it, a function that
    /// returns it.
    fn applied(&mut self, generic: &str, class: bool, seen: Seen, out: &mut Vec<String>) {
        for _ in 0..self.src.count(2) {
            let map = self.map(seen, out);
            let at = format!("{generic}<{}>", map.ty);
            match self.src.below(3) {
                0 => {
                    let name = self.member("w");
                    out.push(format!("declare const {name}: {at};"));
                }
                1 => {
                    let (name, doc) = (self.fresh("Ks"), self.comment(Vec::new()));
                    let head = if class { "declare class" } else { "interface" };
                    out.push(format!("{doc}{head} {name} extends {at} {{}}"));
                    if !class && self.src.flip() {
                        let variable = self.member("w");
                        out.push(format!("declare var {variable}: {name};"));
                    }
                }
                _ => {
                    let name = self.member("g");
                    out.push(format!("{}declare function {name}(): {at};", self.doc()));
                }
            }
            self.valued(&map, out);
        }
    }
}

/// How many erased shapes there are, one for each place the IR states
/// less than is written, and how many of them there were at first.
const ERASED: usize = 36;
const FIRST: usize = 16;
/// The one that names the map as the argument of a generic that only
/// keys it: a map there too, which the IR that states less validates as.
const PASSED_ON: usize = 25;
/// The one that declares the map it names, which a `this` of its own
/// makes a value.
const OWN: usize = 34;
/// The one that names the map at a generic TypeScript's lib has too,
/// which the text declares again: a value beside a lib, where the
/// declaration adds to the lib's.
const AGAIN: usize = 35;

/// The keys of a mapped type over `M` that hold its `keyof` and aren't
/// one: the evaluator reads the object as `M` through each.
const MAPPED_KEYS: &[&str] = &[
    "Extract<keyof M, string>",
    "Exclude<keyof M, never>",
    "keyof M & string",
];

/// How a text declares again a generic TypeScript's lib has too
/// (LOWERING.md, "An interface the lib declares too").
#[derive(Clone, Copy, PartialEq)]
enum Again {
    /// A global interface named as a class or an interface of the std
    /// lib IR, or as a type the producer reads with no declaration.
    /// Beside a lib IR it adds to the lib's: every reference lowers as
    /// it does with no such block, and the block declares nothing.
    Adds,
    /// A global interface of the web platform's, which no lib IR
    /// declares: the text's own.
    Own,
    /// An interface of a namespace, which is the namespace's own and
    /// shadows the lib's there.
    Local,
}

/// The generics TypeScript's lib declares that a text declares again:
/// each with its type parameters, as the lib writes them, the arguments
/// before the one a map is, and how it is declared.
const LIBS: &[(&str, &str, &str, Again)] = &[
    ("Promise", "<T>", "", Again::Adds),
    ("PromiseLike", "<T>", "", Again::Adds),
    ("Set", "<T>", "", Again::Adds),
    ("Map", "<K, V>", "string, ", Again::Adds),
    ("WeakMap", "<K extends WeakKey, V>", "object, ", Again::Adds),
    (
        "Iterable",
        "<T, TReturn = any, TNext = any>",
        "",
        Again::Adds,
    ),
    ("ArrayLike", "<T>", "", Again::Adds),
    ("ReadableStream", "<R = any>", "", Again::Own),
    ("Promise", "<T>", "", Again::Local),
    ("Set", "<T>", "", Again::Local),
    ("Map", "<K, V>", "string, ", Again::Local),
];

/// The erased shapes (LOWERING.md, "Reach"): a function, a class or a
/// variable, which exist at runtime, names a map
/// only where the lowering reads a type as less than it is written. The
/// map is a value for it, so an `interface` of the IR however it is
/// keyed. They are drawn after the keyed shapes, whose maps they name.
/// Six of the last seven name it where the walk of the source has a
/// reading of its own, which nothing of the IR shows. The last names it
/// at a generic the lib has too: the lib's, where the text is read
/// beside one and adds to it, and the text's own where it isn't, whose
/// type parameter nothing of the text reads as a value.
impl Dts<'_, '_> {
    /// Up to two erased shapes, each of a map declared for a keyed
    /// shape, and each of its declarations put somewhere among those of
    /// `from..to`. One that keys a map keys one from `keyed` on, and a
    /// generic's type parameter has a bound at times where `bounded`.
    /// Gives `to`, past what was put.
    fn erased(&mut self, from: usize, mut to: usize, keyed: usize, bounded: bool) -> usize {
        for _ in 0..self.src.count(2) {
            if self.maps.is_empty() {
                break;
            }
            let map = self.src.pick(&self.maps).clone();
            let mut out = Vec::new();
            // The first shapes are drawn by the bytes that drew them when
            // there were no others, the share of all that is theirs, so
            // most texts with one are what they were.
            let draw = self.src.byte() as usize;
            let kept = 256 * FIRST / ERASED / FIRST * FIRST;
            let shape = match draw < kept {
                true => draw % FIRST,
                false => FIRST + (draw - kept) % (ERASED - FIRST),
            };
            self.erasure(shape, &map, keyed, bounded, &mut out);
            for decl in out {
                let at = to - self.src.below(to - from + 1);
                self.items.insert(at, decl);
                to += 1;
            }
            if !matches!(shape, PASSED_ON | OWN | AGAIN) {
                self.whole.push(map.ty);
            }
        }
        to
    }

    /// A class or an interface of the text, at `A` where it takes an
    /// argument, or `unknown` where it declares none.
    fn event(&mut self) -> String {
        match self.classes.is_empty() {
            true => "unknown".into(),
            false => match self.src.pick(&self.classes).clone() {
                (name, true) => format!("{name}<A>"),
                (name, false) => name,
            },
        }
    }

    /// The erased shape `shape` of `map`: what names it, and what that
    /// is written with. One that keys a map keys one from `keyed` on, and
    /// a generic that keys its type parameter bounds it at times where
    /// `bounded`: with no bound the producer reads no key.
    fn erasure(
        &mut self,
        shape: usize,
        map: &Keyed,
        keyed: usize,
        bounded: bool,
        out: &mut Vec<String>,
    ) {
        let m = &map.ty;
        let bound = |g: &mut Self| match bounded && g.src.flip() {
            true => " extends Record<string, any>",
            false => "",
        };
        let conditional = format!("{m} extends object ? {m} : never");
        // A second map, another where there is one, named as the first
        // is.
        let second = |g: &mut Self| {
            let others = g.maps.iter().filter(|other| other.ty != *m);
            let others: Vec<String> = others.map(|other| other.ty.clone()).collect();
            let n = match others.is_empty() {
                true => m.clone(),
                false => g.src.pick(&others).clone(),
            };
            g.whole.push(n.clone());
            n
        };
        let signature = match shape {
            // A type predicate, and a `this` parameter, a function's and
            // a function type's: dropped.
            0 => format!("(x: unknown): x is {m}"),
            1 => format!("(this: {m}): void"),
            2 => format!("(cb: (this: {m}) => void): void"),
            // A type with no IR type: a conditional, a constructor type,
            // and an intersection, read as one part.
            3 => format!("(): {conditional}"),
            4 => format!("(x: new () => {m}): void"),
            5 => format!("<T>(x: T & {m}): void"),
            // A bound that is no class, interface or enum: left out.
            6 => format!("<T extends {m}[]>(x: T): void"),
            7 => format!("<T extends {m} | undefined>(x: T): T"),
            // The object of an index the producer can't evaluate.
            8 => format!("(): [{m}, string][0]"),
            // The argument of an alias the IR doesn't declare.
            9 => {
                let alias = self.fresh("Ku");
                out.push(format!(
                    "type {alias}<T> = T extends Promise<infer V> ? V : T;"
                ));
                format!("(): {alias}<{m}>")
            }
            // A parent that lowers to no parent.
            10 => {
                let (child, own) = (self.fresh("Kl"), self.member("p"));
                out.push(format!(
                    "interface {child} extends Array<{m}> {{ {own}: string; }}"
                ));
                format!("(): {child}")
            }
            // A type parameter's default, which the IR has none of, of a
            // class.
            11 => {
                let (class, method) = (self.fresh("Ke"), self.member("r"));
                out.push(format!(
                    "declare class {class}<T = {conditional}> {{ {method}(): T; }}"
                ));
                return;
            }
            // What a class `implements`, which is no parent: it declares
            // the map's properties again, as TypeScript has it.
            12 => {
                let (class, own) = (self.fresh("Ke"), map.declared.join(" "));
                out.push(format!("declare class {class} implements {m} {{ {own} }}"));
                return;
            }
            // A member with a computed key, which isn't lowered.
            13 => {
                let (key, class) = (self.fresh("s"), self.fresh("Ke"));
                out.push(format!("declare const {key}: unique symbol;"));
                out.push(format!("declare class {class} {{ [{key}]: {m}; }}"));
                return;
            }
            // A construct signature of an interface no `var` constructs
            // with, and a call signature beside a property: skipped.
            14 | 15 => {
                let (callable, variable) = (self.fresh("Kf"), self.member("w"));
                let own = self.member("p");
                out.push(match shape {
                    14 => format!("interface {callable} {{ new (): {m}; }}"),
                    _ => format!("interface {callable} {{ (x: {m}): void; {own}: number; }}"),
                });
                out.push(format!("declare const {variable}: {callable};"));
                return;
            }
            // A `this` parameter of a method and of a function that key a
            // map, this one or another, and read it where an index of it
            // is read.
            16 | 17 => {
                let over = match self.maps.len() > keyed {
                    true => self.maps[keyed + self.src.below(self.maps.len() - keyed)].clone(),
                    false => map.clone(),
                };
                let result = match gaps::lookup_unread(self, &over) {
                    true => "void".to_string(),
                    false => format!("{}[K]", over.ty),
                };
                let keys = format!("<K extends keyof {}>", over.ty);
                if shape == 17 {
                    format!("{keys}(this: {m}, key: K): {result}")
                } else {
                    let (class, method) = (self.fresh("Ke"), self.member("n"));
                    out.push(format!(
                        "declare class {class} {{ {method}{keys}(this: {m}, k: K): {result}; }}"
                    ));
                    return;
                }
            }
            // A method's `this` parameter beside what its doc comment
            // states of its result.
            18 | 19 => {
                let (class, method) = (self.fresh("Ke"), self.member("n"));
                let (tag, result) = match shape {
                    18 => ("@tw-abi u32", "number"),
                    _ => ("@tw-nullish", "string | null"),
                };
                let member = format!(
                    "{}{method}(this: {m}): {result};",
                    self.comment(vec![tag.into()])
                );
                out.push(block(format!("declare class {class}"), &[member]));
                return;
            }
            // Two arms of one union, each read as less: conditionals,
            // and function types with a `this` parameter.
            20 => {
                let n = second(self);
                format!("(x: ({conditional}) | ({n} extends object ? {n} : never)): void")
            }
            21 => {
                let n = second(self);
                format!("(x: string | ((this: {m}) => void) | ((this: {n}) => void)): void")
            }
            // A construct and a call signature in another block of an
            // interface than its property's: the variable is at times
            // left out of the second, an interface nothing reaches.
            22 | 23 => {
                let (callable, own) = (self.fresh("Kf"), self.member("p"));
                out.push(format!("interface {callable} {{ {own}: string }}"));
                let valued = match shape {
                    22 => {
                        out.push(format!(
                            "interface {callable} {{ new (x: {m}): {callable} }}"
                        ));
                        true
                    }
                    _ => {
                        let method = self.member("q");
                        out.push(format!(
                            "interface {callable} {{ (x: {m}): void; {method}(): void }}"
                        ));
                        self.src.flip()
                    }
                };
                if valued {
                    let variable = self.member("w");
                    out.push(format!("declare const {variable}: {callable};"));
                }
                return;
            }
            // An alias nothing names, of a union the IR declares an enum
            // for, with a `this` parameter in an arm.
            24 => {
                let (alias, event) = (self.fresh("Kl"), self.event());
                out.push(format!(
                    "type {alias} = string | ((this: {m}, ev: {event}) => void);"
                ));
                return;
            }
            // A class's type parameter that a `this` parameter alone
            // names, as the argument of a generic that keys its own:
            // nothing the IR states names it, and no value of its
            // argument crosses.
            PASSED_ON => {
                let (keyed, class) = (self.fresh("Ke"), self.fresh("Ke"));
                let (key, method) = (self.member("q"), self.member("n"));
                let (variable, bound) = (self.member("w"), bound(self));
                out.push(format!(
                    "declare class {keyed}<T{bound}> {{ {key}<K extends keyof T>(k: K): void; }}"
                ));
                out.push(format!(
                    "declare class {class}<X{bound}> {{ {method}(this: {keyed}<X>): void; }}"
                ));
                out.push(format!("declare const {variable}: {class}<{m}>;"));
                return;
            }
            // A union's arm that is its class's type parameter, which
            // the enum the union declares reads as `Any`, beside a
            // method that keys the parameter.
            26 => {
                let (class, key) = (self.fresh("Ke"), self.member("q"));
                let (method, variable) = (self.member("r"), self.member("w"));
                let bound = bound(self);
                out.push(format!(
                    "declare class {class}<T{bound}> {{ {key}<K extends keyof T>(k: K): void; \
                     {method}(next: T | ((prev: T) => T)): void; }}"
                ));
                out.push(format!("declare const {variable}: {class}<{m}>;"));
                return;
            }
            // A property of an interface that is keyed alone, which a
            // utility type copies: a constructor type, with no IR type.
            27 => {
                let (keyed, own) = (self.fresh("Kl"), self.member("p"));
                let (other, key) = (self.member("q"), self.member("h"));
                out.push(format!(
                    "interface {keyed} {{ {own}: new () => {m}; {other}: string }}"
                ));
                out.push(format!(
                    "declare function {key}<K extends keyof {keyed}>(k: K): void;"
                ));
                format!("(): Pick<{keyed}, \"{own}\">")
            }
            // A generic alias, which is read at each use: an object type
            // beside `null`, with a type predicate over its parameter.
            28 => {
                let (alias, own) = (self.fresh("Ku"), self.member("p"));
                let (other, class) = (self.member("q"), self.fresh("Ke"));
                let property = self.member("r");
                out.push(format!(
                    "type {alias}<T> = {{ {own}: (x: unknown) => x is T; {other}: number }} | null;"
                ));
                out.push(format!(
                    "declare class {class} {{ {property}: {alias}<{m}>; }}"
                ));
                return;
            }
            // A `keyof` in the keys of a mapped type, under a utility
            // type or in an intersection: the object is one of the map's
            // keys, a value of it.
            29 => {
                let keys = self.src.pick(MAPPED_KEYS).replace('M', m);
                let mapped = format!("{{ [K in {keys}]: {m}[K] }}");
                match self.src.flip() {
                    true => format!("(x: {mapped}): void"),
                    false => format!("(): {mapped}"),
                }
            }
            // The same over the type parameter of a class or an interface
            // that keys it, and a property of one that is a function type
            // with a type parameter of that name: the parse binds none
            // of a function type's own, so it is the generic's.
            30 | 33 => {
                let (generic, key) = (self.fresh("Ke"), self.member("q"));
                let (member, variable) = (self.member("r"), self.member("w"));
                let bound = bound(self);
                let member = match shape {
                    30 => {
                        let keys = self.src.pick(MAPPED_KEYS).replace('M', "T");
                        let mapped = format!("{{ [K in {keys}]: T[K] }}");
                        match self.src.flip() {
                            true => format!("{member}(x: {mapped}): void;"),
                            false => format!("{member}(): {mapped};"),
                        }
                    }
                    _ => format!("{member}: <T>(x: T) => T;"),
                };
                let head = match self.src.flip() {
                    true => "declare class",
                    false => "interface",
                };
                out.push(format!(
                    "{head} {generic}<T{bound}> {{ {key}<K extends keyof T>(k: K): void; {member} }}"
                ));
                out.push(format!("declare const {variable}: {generic}<{m}>;"));
                return;
            }
            // An `infer` name that is the map's, read past the branch it
            // is bound in: the declaration.
            31 => {
                let alias = self.fresh("Ku");
                out.push(format!(
                    "type {alias}<T> = T extends Promise<infer {m}> ? never : {m};"
                ));
                format!("(): {alias}<string>")
            }
            // A function type's own type parameter of the map's name.
            32 => format!("(cb: <{m}>(x: {m}) => void): void"),
            // A map with a property of `this`, which is the map: one
            // declared here, keyed as any other.
            OWN => {
                let (name, first) = (self.fresh("Km"), self.fresh("e"));
                let (own, this) = (self.member("p"), Ty::Word("this"));
                let ty = match self.src.below(3) {
                    0 => this,
                    1 => Ty::Array(Box::new(this)),
                    _ => {
                        let param = Param {
                            name: "x".into(),
                            optional: false,
                            rest: false,
                            ty: this,
                        };
                        Ty::Fn(vec![param], Box::new(Ty::Word("void")))
                    }
                };
                let declared = vec![format!("{first}: A;"), format!("{own}: {ty};")];
                out.push(format!("interface {name} {{ {} }}", declared.join(" ")));
                self.whole.push(name.clone());
                self.keyed_signature(&Keyed {
                    ty: name,
                    props: Some(vec![(false, Ty::named("A")), (false, ty)]),
                    declared,
                })
            }
            // A generic TypeScript's lib has too, declared again with a
            // member of the text's. A global interface is declared once
            // in a text, with what names it first. One that adds to a
            // lib's is the lib's beside one, which reads its parameters
            // as the text doesn't write, so its argument is a value
            // there. One of the web platform's, and one of a namespace,
            // is the text's own, and its argument a map still: the text
            // is held to an IR that validates.
            _ => {
                let (lib, tparams, before, again) = *self.src.pick(LIBS);
                let result = format!("(): {lib}<{before}{m}>");
                if again == Again::Local {
                    let (namespace, member) = (self.fresh("Kn"), self.member("q"));
                    let name = self.member("h");
                    let members = [
                        format!("interface {lib}{tparams} {{ {member}(): void; }}"),
                        format!("function {name}{result};"),
                    ];
                    out.push(block(format!("declare namespace {namespace}"), &members));
                    return;
                }
                if !self.reopened.contains(&lib) {
                    self.reopened.push(lib);
                    let member = self.member("q");
                    let block = format!("interface {lib}{tparams} {{ {member}(): void; }}");
                    if again == Again::Adds {
                        self.adding.push((block.clone(), lib, member));
                    }
                    out.push(block);
                }
                if again == Again::Adds {
                    self.merged.push(m.clone());
                }
                result
            }
        };
        let name = self.member("h");
        out.push(format!("declare function {name}{signature};"));
    }
}

/// Whether a method or a function returns a `Promise` of its result, by
/// what the draw of its kind leaves over: one in four does.
fn later(spare: usize) -> bool {
    spare % 4 == 3
}

/// One type in the positions the spec reads alike, as the members of a
/// class `Sib`: `lead` takes it before another parameter, `last` after
/// every other, `opt` as an optional one, `res` returns it, `prop` and
/// `maybe` hold it, and the rest nest it. A suffix says how a member
/// writes the type: `_s` through `type S`, `_g` as the argument of
/// `type G<X> = X`, and `_n`, `_u` and `_b` with `null`, `undefined` and
/// both.
///
/// `later` returns a `Promise` of the type, and a suffix says how a
/// member like it fails: each `t` is a line of its `@throws`, of `n` for
/// `never`, `e` and `x` for two types, `u` for the union of the two, `m`
/// for `never | E` and `p` for prose alone. The first three are written
/// through `type SP = Promise<T>` too, as `_s`.
pub fn siblings(src: &mut Source, target: For) -> String {
    sided(src, target).inline
}

/// The text of [`siblings`], and the same with its `@throws` and its
/// `@tw-feature`s in a side file (LOWERING.md, "`--annotate` side
/// files"). The producer's has members that state a deprecation and a
/// feature, which draw nothing.
pub struct Sided {
    /// Each tag on its member.
    pub inline: String,
    /// The text without its tags.
    pub plain: String,
    /// `Sib` with only the members that have a tag, each under its own.
    pub side: String,
}

pub fn sided(src: &mut Source, target: For) -> Sided {
    let stating = matches!(target, For::Ir { .. });
    let mut g = Dts::new(src, target);
    let t = g.ty(Pos::Value);
    g.base("Holder");
    let (n, u, b) = (
        t.clone().or(&[NULL]),
        t.clone().or(&[UNDEFINED]),
        t.clone().or(&[NULL, UNDEFINED]),
    );
    let array = Ty::Array(Box::new(t.clone()));
    let written = gaps::Siblings::of(&g, &t);
    let mut members = vec![
        format!("lead(x: {t}, n: number): void;"),
        format!("lead_n(x: {n}, n: number): void;"),
        format!("lead_u(x: {u}, n: number): void;"),
        format!("lead_b(x: {b}, n: number): void;"),
        format!("last(x: {t}): void;"),
        format!("last_u(x: {u}): void;"),
        format!("last_b(x: {b}): void;"),
        format!("opt(x?: {t}): void;"),
        format!("opt_n(x?: {n}): void;"),
        format!("res(): {t};"),
        format!("res_n(): {n};"),
        format!("res_u(): {u};"),
        format!("res_b(): {b};"),
        format!("prop: {t};"),
        format!("prop_b: {b};"),
        format!("maybe?: {t};"),
        format!("maybe_n?: {n};"),
    ];
    let mut put = |written: bool, member: String| {
        if written {
            members.push(member);
        }
    };
    put(written.aliased, "lead_s(x: S, n: number): void;".into());
    put(written.aliased, "last_s(x: S): void;".into());
    put(written.aliased, "opt_s(x?: S): void;".into());
    put(written.aliased, "res_s(): S;".into());
    put(written.aliased, "prop_s: S;".into());
    put(written.aliased, "maybe_s?: S;".into());
    put(
        written.generic,
        format!("lead_g(x: G<{t}>, n: number): void;"),
    );
    put(written.generic_last, format!("last_g(x: G<{t}>): void;"));
    put(written.generic, format!("res_g(): G<{t}>;"));
    put(written.generic_last, format!("prop_g: G<{t}>;"));
    put(written.nested, format!("res_e(): {array};"));
    put(written.later, format!("later(): Promise<{t}>;"));
    put(
        written.nested,
        format!("elem(x: {array}, n: number): void;"),
    );
    put(
        written.nested,
        format!("field(x: [{t}, string], n: number): void;"),
    );
    put(
        written.nested,
        format!("arg(x: Holder<{t}>, n: number): void;"),
    );
    put(
        written.nested,
        format!("cbp(x: (a: {t}) => void, n: number): void;"),
    );
    put(
        written.nested,
        format!("cbr(x: () => {t}, n: number): void;"),
    );
    put(written.nn, format!("nn(): NonNullable<{n}>;"));
    put(
        written.nul,
        format!("/** @tw-nullish */ nul(x: {t}, n: number): {t};"),
    );
    put(
        written.nul_s,
        "/** @tw-nullish */ nul_s(x: S, n: number): S;".into(),
    );
    let (e, x) = (*g.src.pick(ERRORS), *g.src.pick(ERRORS));
    if e.contains("Fault") || x.contains("Fault") {
        g.base("Fault");
    }
    let throws = |of: &str| format!("@throws {{{of}}}");
    let prose = "@throws when it fails".to_string();
    let either = format!("{x} | {e}");
    // What a `Promise` rejects with, each through `SP` too, and then
    // the forms the tag takes.
    let rows = [
        ("_tn", vec![throws("never")]),
        ("_te", vec![throws(e)]),
        ("_tx", vec![throws(x)]),
    ];
    let forms = [
        ("_tu", vec![throws(&either)]),
        ("_tm", vec![throws(&format!("never | {e}"))]),
        ("_tp", vec![throws("string"), prose.clone()]),
        ("_tx_te", vec![throws(x), throws(e)]),
        ("_tn_tp", vec![throws("never"), prose]),
    ];
    put(written.later_s, "later_s(): SP;".into());
    // The members with a tag, each as its doc comment's lines and its
    // text.
    let mut tagged = Vec::new();
    let mut tag = |written: bool, lines: &[String], member: String| {
        if written {
            tagged.push((lines.to_vec(), member));
        }
    };
    for (suffix, lines) in &rows {
        let later = format!("later{suffix}(): Promise<{t}>;");
        tag(written.later, lines, later);
        tag(written.later_s, lines, format!("later{suffix}_s(): SP;"));
    }
    for (suffix, lines) in &forms {
        let later = format!("later{suffix}(): Promise<{t}>;");
        tag(written.later, lines, later);
    }
    if stating {
        members.extend(DEPRECATED.iter().map(|m| m.to_string()));
        for (lines, member) in FEATURED {
            let lines: Vec<String> = lines.iter().map(|l| l.to_string()).collect();
            tag(true, &lines, member.to_string());
        }
    }
    g.push(format!(
        "type S = {t};\ntype SN = {n};\ntype G<X> = X;\ntype SP = Promise<{t}>;"
    ));
    let class = |members: Vec<String>| {
        let lines: Vec<&str> = members.iter().flat_map(|m| m.lines()).collect();
        format!("declare class Sib {{\n  {}\n}}\n", lines.join("\n  "))
    };
    let with = |tags: bool| {
        let member = |(lines, member): &(Vec<String>, String)| {
            let lines = if tags { &lines[..] } else { &[] };
            format!("{}{member}", doc_comment(lines))
        };
        tagged.iter().map(member).collect::<Vec<String>>()
    };
    let declared = g.finish();
    let body = |tags: bool| {
        let members = members.iter().cloned().chain(with(tags));
        format!("{declared}{}", class(members.collect()))
    };
    Sided {
        inline: body(true),
        plain: body(false),
        side: class(with(true)),
    }
}

impl Dts<'_, '_> {
    /// Whether `f` holds of a type in `t`, or in an alias or a property
    /// it names.
    pub(crate) fn any(&self, t: &Ty, f: &dyn Fn(&Ty) -> bool) -> bool {
        t.any(|t| match t {
            Ty::Ref(name, _) => {
                let alias = self.aliases.iter().find(|a| a.name == *name);
                f(t) || alias.is_some_and(|a| self.any(&a.body, f))
            }
            Ty::Index(base, key) => {
                let prop = self.dicts.iter().find_map(|d| {
                    let named = matches!(&**base, Ty::Ref(n, _) if *n == d.name);
                    d.props.iter().find(|p| named && p.name == *key)
                });
                f(t) || prop.is_some_and(|p| self.any(&p.ty, f))
            }
            t => f(t),
        })
    }
}
