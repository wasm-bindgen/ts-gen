//! Small `.d.ts` texts, over the declarations and types whose lowering
//! turns on `null` and `undefined` (IR.md §9, CONVENTIONS.md).
//!
//! This is the producer's input, and through it the Rust generator's, so
//! every text is one TypeScript accepts: a name is declared before it's
//! read, an alias names only the aliases before it, `void` and `never`
//! are results, and a type parameter is named only where it's in scope.
//! Names are numbered across the whole text, so a member is found by its
//! name alone.

use std::fmt::{self, Write as _};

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
    fn subst(&self, arg: &Ty) -> Ty {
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

/// Which stage a text is for: each steps around its own gaps.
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

    fn top_word(t: &Ty) -> bool {
        matches!(t, Ty::Word("any" | "unknown"))
    }
}

struct Alias {
    name: String,
    generic: bool,
    body: Ty,
}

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
];

const DEPTH: u32 = 3;

pub struct Dts<'s, 'a> {
    pub src: &'s mut Source<'a>,
    pub target: For,
    /// Finished declarations, each after the aliases it names.
    items: Vec<String>,
    aliases: Vec<Alias>,
    /// The classes and interfaces declared so far, and whether each takes
    /// an argument.
    classes: Vec<(String, bool)>,
    /// The dictionaries declared so far, the base one first, which
    /// `Partial` and an indexed access read.
    dicts: Vec<Dict>,
    /// Inside the parameters of a member declared more than once, where
    /// no alias of a function type is named (the README's gaps).
    overloaded: bool,
    /// Inside the argument of `NonNullable` or `Exclude`, where no alias
    /// is named (the README's gaps).
    excluding: bool,
    /// Writing a function type's parameters, or an optional method's.
    function: bool,
    /// Inside a tuple, where for Rust no alias is named and nothing is
    /// `any`, `unknown`, a function type or a literal union (the
    /// README's gaps).
    tuple: bool,
    /// How many types the one being written is inside: an alias's body
    /// counts as one. For Rust a literal union is inside none (the
    /// README's gaps).
    inside: u32,
    /// Inside a function type that is inside another type, where for
    /// Rust no utility type is written (the README's gaps).
    nested: bool,
    /// The `BASE` declarations a type names.
    base: [bool; BASE.len()],
    /// The type parameter in scope.
    tparam: Option<&'static str>,
    /// The namespace being written, which qualifies its declarations.
    namespace: Option<String>,
    /// Whether the text has a utility type, and whether it has a
    /// namespace: it has one or the other (the README's gaps).
    evaluated: bool,
    namespaced: bool,
    depth: u32,
    next: u32,
}

/// A whole `.d.ts`.
pub fn file(src: &mut Source, target: For) -> String {
    let mut g = Dts::new(src, target);
    for _ in 0..1 + g.src.count(4) {
        let d = g.decl();
        g.push(d);
    }
    g.finish()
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
            excluding: false,
            function: false,
            tuple: false,
            inside: 0,
            nested: false,
            base: [false; BASE.len()],
            tparam: None,
            namespace: None,
            evaluated: false,
            namespaced: false,
            depth: 0,
            next: 0,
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
        let mut out = String::from("declare class A {}\n");
        for (used, (_, decl)) in self.base.iter().zip(BASE) {
            if *used {
                let _ = writeln!(out, "{decl}");
            }
        }
        for item in &self.items {
            let _ = writeln!(out, "{item}");
        }
        out
    }

    fn fresh(&mut self, prefix: &str) -> String {
        self.next += 1;
        format!("{prefix}{}", self.next)
    }

    /// A function's name, a member's or a variable's. It doesn't end in
    /// a digit, as an overload the producer renames does (the README's
    /// gaps).
    fn member(&mut self, prefix: &str) -> String {
        self.fresh(prefix) + "x"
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
            // For Rust, not in a tuple (the README's gaps).
            13 if !(self.target == For::Rust && self.tuple) => self.function(),
            14 => self.class(),
            15 | 16 => self.alias(),
            17 if !self.namespaced && !(self.target == For::Rust && self.nested) => self.utility(),
            18 => {
                let d = self.dict();
                let props = &self.dicts[d].props;
                let key = props[self.src.below(props.len())].name.clone();
                let t = Ty::Index(Box::new(Ty::named(&self.dicts[d].name)), key);
                // For Rust, not an optional `any` or `unknown`, not a
                // literal union, and in a tuple not what a tuple doesn't
                // hold (the README's gaps).
                let arms = self.arms(&t);
                let gap = arms.top() && (arms.null || arms.undefined)
                    || arms.values.iter().any(|t| matches!(t, Ty::Lit(_)))
                    || self.tuple
                        && self.any(&t, &|t| matches!(t, Ty::Fn(..)) || Arms::top_word(t));
                match self.target == For::Rust && gap {
                    true => Ty::named("A"),
                    false => t,
                }
            }
            // For Rust, only where a member's own type is written, and
            // not in an overload or under a type parameter (the README's
            // gaps).
            _ if self.target == For::Rust
                && (self.inside > 0 || self.overloaded || self.tparam.is_some()) =>
            {
                self.leaf(pos)
            }
            _ => self.literals(),
        };
        self.inside -= around;
        self.depth -= 1;
        t
    }

    fn leaf(&mut self, pos: Pos) -> Ty {
        let kind = self.src.below(12);
        // For Rust, not an empty or a literal alone, not `any` or
        // `unknown` in a tuple, and not `object` in an overload (the
        // README's gaps).
        let gap =
            matches!(kind, 4 | 5 | 8) || kind == 3 && self.tuple || kind == 9 && self.overloaded;
        if self.target == For::Rust && gap {
            return Ty::named("A");
        }
        match kind {
            0 | 1 => Ty::named("A"),
            2 => Ty::Word(self.src.pick(PRIMITIVES)),
            3 => Ty::Word(self.src.pick(&["any", "unknown"])),
            4 => NULL,
            5 => UNDEFINED,
            6 => Ty::named(&self.base("B")),
            7 => self.tparam.map_or(Ty::named("A"), Ty::Word),
            8 => Ty::Lit(self.src.pick(LITERALS)),
            9 => Ty::Word("object"),
            10 if pos == Pos::Result => Ty::Word("void"),
            11 if pos == Pos::Result => Ty::Word("never"),
            _ => Ty::named("A"),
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
        // For Rust, no empty beside `any`, `unknown`, `never` or a
        // literal, and none in an overload's parameter (the README's
        // gaps).
        if self.target == For::Rust {
            let arms = self.arms(&inner);
            let literal = arms.values.iter().any(|t| matches!(t, Ty::Lit(_)));
            let alone = arms.values.is_empty() || arms.top() || literal;
            if alone || self.overloaded {
                return inner;
            }
        }
        if self.src.chance(32) {
            let mut arms = empties.to_vec();
            arms.push(inner);
            return Ty::Union(arms);
        }
        inner.or(empties)
    }

    fn literals(&mut self) -> Ty {
        // For Rust, each cases to an identifier (the README's gaps).
        let n = LITERALS.len() - 2 * usize::from(self.target == For::Rust);
        let from = self.src.below(n - 1);
        let mut arms = vec![Ty::Lit(LITERALS[from]), Ty::Lit(LITERALS[from + 1])];
        let empties = self.src.below(4);
        // For Rust, with no empty (the README's gaps).
        match empties * usize::from(self.target != For::Rust) {
            0 => {}
            1 => arms.push(NULL),
            2 => arms.push(UNDEFINED),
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
            // For Rust, a function type's parameters are all required,
            // and an overload's (the README's gaps).
            let required = self.target == For::Rust && (self.function || self.overloaded);
            optional |= self.src.chance(64) && !required;
            let ty = self.ty(Pos::Value);
            // For Rust, an overload's parameter has no empty (the README's gaps).
            let plain = self.target == For::Rust && self.overloaded;
            let ty = match plain && self.any(&ty, &|t| t.is_empty()) {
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
        // For Rust, no rest after a parameter with both empties, and none
        // in an overload (the README's gaps).
        let both = |p: &Param| {
            let arms = self.arms(&p.ty);
            arms.null && (arms.undefined || p.optional)
        };
        let rest = !(self.target == For::Rust && (self.overloaded || out.iter().any(both)));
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
        // For Rust, a namespace doesn't name its own classes, which it
        // would by their qualified names (the README's gaps).
        let ns = self.namespace.as_ref();
        if self.target == For::Rust && ns.is_some_and(|ns| name.starts_with(&format!("{ns}."))) {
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
        // Not under a utility type, for Rust not in a tuple, and an
        // alias of a function type not in an overload (the README's gaps).
        let in_tuple = self.target == For::Rust && self.tuple;
        if self.excluding || in_tuple || self.overloaded && self.function_alias(i) {
            return Ty::named("A");
        }
        let name = self.aliases[i].name.clone();
        if !self.aliases[i].generic {
            return Ty::named(&name);
        }
        // Not without a value (`null`, `undefined`, `never`), not `any`
        // or `unknown`, and not with `undefined` (the README's gaps).
        let arg = self.ty(Pos::Value);
        let arms = self.arms(&arg);
        // For Rust, with no empty, function type, `any` or `unknown`
        // either (the README's gaps).
        let unread = |t: &Ty| {
            let arms = self.arms(t);
            arms.null || arms.undefined || arms.top() || matches!(t, Ty::Fn(..))
        };
        let unread = self.target == For::Rust && self.any(&arg, &unread);
        match arms.values.is_empty() || arms.undefined || arms.top() || unread {
            true => Ty::apply(&name, Ty::named("A")),
            false => Ty::apply(&name, arg),
        }
    }

    /// Whether alias `i` names a function type, itself or through
    /// another alias or a utility type, which the IR keeps an alias for.
    fn function_alias(&self, i: usize) -> bool {
        let arms = self.arms(&self.aliases[i].body);
        arms.values.iter().any(|t| matches!(t, Ty::Fn(..)))
    }

    /// `type T1 = ...;` or `type T1<X> = ...;`, over the aliases before
    /// it. Gives its index.
    pub fn declare_alias(&mut self) -> usize {
        let generic = self.src.chance(64);
        self.inside += 1;
        let body = self.scoped(generic.then_some("X"), |g| g.ty(Pos::Value));
        self.inside -= 1;
        // Not a type an alias is promoted for, and for Rust not one
        // with an empty (the README's gaps).
        let arms = self.arms(&body);
        let both = |t: &Ty| {
            let arms = self.arms(t);
            arms.null && arms.undefined
        };
        let empty = arms.null || arms.undefined || self.any(&body, &both);
        // Nor, for Rust, a generic alias's function type.
        let applied = matches!(&body, Ty::Ref(_, args) if !args.is_empty())
            && arms.values.iter().any(|t| matches!(t, Ty::Fn(..)));
        let unread = self.target == For::Rust && (empty || applied);
        let body = match self.promoted(&body) || unread {
            true => Ty::named("A"),
            false => body,
        };
        // A parameter the body doesn't name is left out (the README's gaps).
        let generic = generic && body.any(|t| *t == Ty::Word("X"));
        let name = self.fresh("T");
        let tparams = if generic { "<X>" } else { "" };
        self.items.push(format!("type {name}{tparams} = {body};"));
        self.aliases.push(Alias {
            name,
            generic,
            body,
        });
        self.aliases.len() - 1
    }

    /// Whether an alias of `t` is promoted to an interface of its own,
    /// with no members or with no name: a utility type that leaves a
    /// class, or a class with an argument that is evaluated.
    fn promoted(&self, t: &Ty) -> bool {
        let utility = |name: &str| matches!(name, "NonNullable" | "Exclude" | "Partial");
        let evaluated = |t: &Ty| match t {
            Ty::Index(..) => true,
            Ty::Ref(name, _) => utility(name),
            _ => false,
        };
        let Ty::Ref(name, args) = t else {
            return false;
        };
        match name.as_str() {
            // Over a `Partial` the alias's interface has the empty name.
            "NonNullable" | "Exclude" => {
                let class = |t: &Ty| matches!(t, Ty::Ref(..) | Ty::Word("object"));
                let partial = |t: &Ty| matches!(t, Ty::Ref(name, _) if name == "Partial");
                self.arms(t).values.iter().any(class) || self.any(t, &partial)
            }
            "Partial" | "Array" | "ReadonlyArray" | "Record" => false,
            _ => match (self.aliases.iter().find(|a| a.name == *name), args.first()) {
                (Some(a), Some(arg)) => self.promoted(&a.body.subst(arg)),
                (Some(a), None) => self.promoted(&a.body),
                (None, _) => args.iter().any(|t| self.any(t, &evaluated)),
            },
        }
    }

    /// Whether an arm of `t`'s union is an alias with an empty.
    fn alias_with_empty(&self, t: &Ty) -> bool {
        match t {
            Ty::Union(ts) => ts.iter().any(|t| self.alias_with_empty(t)),
            Ty::Ref(name, _) if self.aliases.iter().any(|a| a.name == *name) => {
                let arms = self.arms(t);
                arms.null || arms.undefined
            }
            _ => false,
        }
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
        self.evaluated = true;
        let kind = self.src.below(4);
        if kind == 3 {
            let d = self.dict();
            return Ty::apply("Partial", Ty::named(&self.dicts[d].name));
        }
        let outer = std::mem::replace(&mut self.excluding, true);
        let arg = self.ty(Pos::Value);
        self.excluding = outer;
        match kind {
            0 => Ty::apply("NonNullable", arg),
            1 => Ty::Ref("Exclude".into(), vec![arg, NULL]),
            _ => Ty::Ref("Exclude".into(), vec![arg, UNDEFINED]),
        }
    }

    /// `/** @tw-nullish */`, at times.
    fn doc(&mut self) -> &'static str {
        match self.src.chance(16) {
            true => "/** @tw-nullish */ ",
            false => "",
        }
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
        let kinds = if self.namespace.is_some() { 4 } else { 6 };
        match self.src.below(kinds) {
            0 => self.function_decl(),
            1 => self.class_decl(),
            2 => self.interface_decl(),
            3 => self.var_decl(),
            4 if !self.evaluated => self.namespace_decl(),
            _ => {
                self.declare_alias();
                String::new()
            }
        }
    }

    /// `declare function f1(...): T;`, once per overload.
    fn function_decl(&mut self) -> String {
        let name = self.member("f");
        let generic = self.src.chance(32);
        let mut out = String::new();
        let overloads = 1 + usize::from(self.src.chance(48));
        for _ in 0..overloads {
            self.overloaded = overloads > 1;
            let sig = self.scoped(generic.then_some("U"), |g| g.signature());
            self.overloaded = false;
            let (doc, declare) = (self.doc(), self.declare());
            let tparams = if generic { "<U>" } else { "" };
            let _ = writeln!(out, "{doc}{declare}function {name}{tparams}{sig};");
        }
        out.trim_end().to_string()
    }

    /// `(a0: T, a1?: U): R`.
    fn signature(&mut self) -> String {
        let params = self.params();
        format!("({}): {}", list(&params), self.ty(Pos::Result))
    }

    fn var_decl(&mut self) -> String {
        let name = self.member("v");
        let kind = *self.src.pick(&["var", "let", "const"]);
        let ty = self.ty(Pos::Value);
        format!("{}{}{kind} {name}: {ty};", self.doc(), self.declare())
    }

    fn namespace_decl(&mut self) -> String {
        let name = self.fresh("N");
        self.namespaced = true;
        self.namespace = Some(name.clone());
        let mut out = format!("declare namespace {name} {{\n");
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
        self.classes.push((self.qualified(&name), generic));
        let tparams = if generic { "<T>" } else { "" };
        let mut out = format!("{}class {name}{tparams} {{\n", self.declare());
        for _ in 0..self.src.count(5) {
            let kind = self.src.below(8);
            // A static member is outside the class's type parameter.
            let is_static = matches!(kind, 3 | 4);
            let tparam = (generic && !is_static).then_some("T");
            let member = self.scoped(tparam, |g| match kind {
                0 => g.method("", false),
                1 => g.property("").1,
                2 => g.constructor(),
                3 => g.method("static ", false),
                4 => g.property("static ").1,
                5 => g.accessors(),
                6 => g.overloads(),
                _ => g.method("", true),
            });
            for line in member.lines() {
                let _ = writeln!(out, "  {line}");
            }
        }
        out.push('}');
        out
    }

    /// An interface: a dictionary, of properties alone, or class-like.
    fn interface_decl(&mut self) -> String {
        let name = self.fresh("I");
        let dictionary = !self.src.chance(96);
        let generic = !dictionary && self.src.chance(64);
        self.classes.push((self.qualified(&name), generic));
        let tparams = if generic { "<T>" } else { "" };
        let mut out = format!("interface {name}{tparams} {{\n");
        let mut props = Vec::new();
        for _ in 0..self.src.count(5) {
            let kind = if dictionary { 0 } else { self.src.below(4) };
            let member = self.scoped(generic.then_some("T"), |g| match kind {
                0 => {
                    let (prop, text) = g.property("");
                    props.push(prop);
                    text
                }
                1 => g.method("", false),
                2 => g.method("", true),
                _ => g.overloads(),
            });
            for line in member.lines() {
                let _ = writeln!(out, "  {line}");
            }
        }
        out.push('}');
        if dictionary && !props.is_empty() {
            let name = self.qualified(&name);
            self.dicts.push(Dict { name, props });
        }
        out
    }

    /// `m1(...): T;`, or `m1?(...): T;`.
    fn method(&mut self, modifiers: &str, optional: bool) -> String {
        let name = self.member("m");
        // An optional method is a property of a function type.
        let outer = std::mem::replace(&mut self.function, optional);
        let signature = self.signature();
        self.function = outer;
        let optional = if optional { "?" } else { "" };
        format!("{}{modifiers}{name}{optional}{signature};", self.doc())
    }

    /// One method declared twice.
    fn overloads(&mut self) -> String {
        let name = self.member("m");
        self.overloaded = true;
        let (first, second) = (self.signature(), self.signature());
        self.overloaded = false;
        format!("{name}{first};\n{name}{second};")
    }

    /// A class can have several, which are overloads.
    fn constructor(&mut self) -> String {
        self.overloaded = true;
        let params = self.params();
        self.overloaded = false;
        format!("constructor({});", list(&params))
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
    fn accessors(&mut self) -> String {
        let name = self.member("p");
        let get = self.ty(Pos::Value);
        // For Rust, no empty beside `any` or `unknown` (the README's gaps).
        let plain = self.target == For::Rust && self.arms(&get).top();
        let set = match self.src.below(3) {
            0 => get.clone(),
            _ if plain => get.clone(),
            1 => get.clone().or(&[NULL]),
            _ => get.clone().or(&[UNDEFINED]),
        };
        format!("get {name}(): {get};\nset {name}(value: {set});")
    }
}

/// One type in the positions the spec reads alike, as the members of a
/// class `Sib`: `lead` takes it before another parameter, `last` after
/// every other, `opt` as an optional one, `res` returns it, `prop` and
/// `maybe` hold it, and the rest nest it. A suffix says how a member
/// writes the type: `_s` through `type S`, `_g` as the argument of
/// `type G<X> = X`, and `_n`, `_u` and `_b` with `null`, `undefined` and
/// both.
///
/// A member the README's gaps are about isn't written, so what the spec
/// says of it goes unchecked.
pub fn siblings(src: &mut Source, target: For) -> String {
    let mut g = Dts::new(src, target);
    let t = g.ty(Pos::Value);
    g.base("Holder");
    let (n, u, b) = (
        t.clone().or(&[NULL]),
        t.clone().or(&[UNDEFINED]),
        t.clone().or(&[NULL, UNDEFINED]),
    );
    let array = Ty::Array(Box::new(t.clone()));
    let arms = g.arms(&t);
    let strict = target == For::Ir { strict: true };
    let gaps = Gaps {
        empty: arms.values.is_empty(),
        literal: arms.literal(),
        top: arms.top(),
        never: arms.values.is_empty() && !arms.null && !arms.undefined,
        undefined: arms.undefined,
        both: arms.null && arms.undefined,
        promoted: g.promoted(&t),
        alias_with_empty: g.alias_with_empty(&t),
        null_inside: g.any(&t, &|t| *t == NULL),
        null_out_of_reach: !g.nullish_reaches(&t),
    };
    // For Rust, an alias with both empties is declared with one, an
    // alias of literals makes the union written out a constant per
    // literal, a `Partial` is a type of its own wherever it's written,
    // and a promoted alias is declared unknown (the README's gaps).
    let both = |t: &Ty| {
        let arms = g.arms(t);
        arms.null && arms.undefined
    };
    let literals = matches!(&t, Ty::Union(ts) if ts.iter().any(|t| matches!(t, Ty::Lit(_))));
    let partial = |t: &Ty| matches!(t, Ty::Ref(name, _) if name == "Partial");
    let unread = g.any(&t, &both) || literals || g.any(&t, &partial) || g.promoted(&t);
    let unread = target == For::Rust && unread;
    let prop = gaps.readonly(gaps.both);
    let maybe = gaps.readonly(gaps.both || arms.null && !strict);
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
        format!("{prop}prop: {t};"),
        format!("{}prop_b: {b};", gaps.readonly(true)),
        format!("{maybe}maybe?: {t};"),
        format!("{}maybe_n?: {n};", gaps.readonly(!strict || arms.undefined)),
    ];
    let mut put = |written: bool, member: String| {
        if written {
            members.push(member);
        }
    };
    put(
        gaps.aliases() && !unread,
        "lead_s(x: S, n: number): void;".into(),
    );
    put(gaps.aliases() && !unread, "last_s(x: S): void;".into());
    put(gaps.aliases() && !unread, "opt_s(x?: S): void;".into());
    put(gaps.aliases() && !unread, "res_s(): S;".into());
    put(gaps.aliases() && !unread, format!("{prop}prop_s: S;"));
    put(gaps.aliases() && !unread, format!("{maybe}maybe_s?: S;"));
    put(
        gaps.generic(),
        format!("lead_g(x: G<{t}>, n: number): void;"),
    );
    put(
        gaps.generic() && !gaps.undefined,
        format!("last_g(x: G<{t}>): void;"),
    );
    put(gaps.generic(), format!("res_g(): G<{t}>;"));
    put(
        gaps.generic() && !gaps.undefined,
        format!("{prop}prop_g: G<{t}>;"),
    );
    put(gaps.nests(), format!("res_e(): {array};"));
    put(gaps.nests() && !unread, format!("later(): Promise<{t}>;"));
    put(gaps.nests(), format!("elem(x: {array}, n: number): void;"));
    put(
        gaps.nests(),
        format!("field(x: [{t}, string], n: number): void;"),
    );
    put(
        gaps.nests(),
        format!("arg(x: Holder<{t}>, n: number): void;"),
    );
    put(
        gaps.nests(),
        format!("cbp(x: (a: {t}) => void, n: number): void;"),
    );
    put(gaps.nests(), format!("cbr(x: () => {t}, n: number): void;"));
    put(
        !gaps.empty && !gaps.alias_with_empty,
        format!("nn(): NonNullable<{n}>;"),
    );
    put(
        !gaps.null_out_of_reach,
        format!("/** @tw-nullish */ nul(x: {t}, n: number): {t};"),
    );
    put(
        gaps.aliases() && !gaps.null_inside,
        "/** @tw-nullish */ nul_s(x: S, n: number): S;".into(),
    );
    g.push(format!("type S = {t};\ntype SN = {n};\ntype G<X> = X;"));
    g.push(format!(
        "declare class Sib {{\n  {}\n}}",
        members.join("\n  ")
    ));
    g.finish()
}

/// What of the README's gaps the type of [`siblings`] meets, each of
/// which leaves some members out.
struct Gaps {
    /// No value: `null`, `undefined` and `never`, which read as `Any!`
    /// in one place and `Any?` in another.
    empty: bool,
    /// One string literal: a constant argument written out, an enum
    /// through an alias, and `str` nested.
    literal: bool,
    /// `any` or `unknown`, which an empty beside a generic alias marks.
    top: bool,
    /// `never`, which an alias reads as `unit`.
    never: bool,
    /// An `undefined`, which a generic alias's argument keeps where the
    /// type written out leaves a parameter or a setter out.
    undefined: bool,
    /// A `null` and an `undefined`, which a setter takes as `T?`.
    both: bool,
    /// A type an alias is promoted for, to an empty interface.
    promoted: bool,
    /// An alias with an empty, which `NonNullable` keeps.
    alias_with_empty: bool,
    /// A `null` somewhere in it, which `@tw-nullish` leaves through an
    /// alias.
    null_inside: bool,
    /// A `null` in a tuple, a function type, an indexed access, an alias
    /// or a utility type, where `@tw-nullish` leaves it.
    null_out_of_reach: bool,
}

impl Gaps {
    /// A property whose setter the gaps are about has none.
    fn readonly(&self, gap: bool) -> &'static str {
        match gap {
            true => "readonly ",
            false => "",
        }
    }

    fn aliases(&self) -> bool {
        !self.literal && !self.promoted && !self.never
    }

    fn generic(&self) -> bool {
        !self.literal && !self.empty && !self.top
    }

    fn nests(&self) -> bool {
        !self.literal && !self.empty
    }
}

impl Dts<'_, '_> {
    /// Whether `f` holds of a type in `t`, or in an alias or a property
    /// it names.
    fn any(&self, t: &Ty, f: &dyn Fn(&Ty) -> bool) -> bool {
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

    /// Whether every `null` of `t` is one `@tw-nullish` collapses: an arm
    /// of its union, or of an array's element or a type argument.
    fn nullish_reaches(&self, t: &Ty) -> bool {
        match t {
            Ty::Word(_) | Ty::Lit(_) => true,
            Ty::Union(ts) => ts.iter().all(|t| self.nullish_reaches(t)),
            Ty::Array(t) => self.nullish_reaches(t),
            Ty::Ref(name, args) if !self.aliases.iter().any(|a| a.name == *name) => {
                let utility = matches!(name.as_str(), "NonNullable" | "Exclude" | "Partial");
                match utility {
                    true => !self.any(t, &|t| *t == NULL),
                    false => args.iter().all(|t| self.nullish_reaches(t)),
                }
            }
            t => !self.any(t, &|t| *t == NULL),
        }
    }
}
