//! Valid IRs, by construction from IR.md's rules.
//!
//! The generator is the validator's dual, written from the spec and not
//! from `validate.rs`: where the validator is a predicate on a type in a
//! position, this samples it. A disagreement between the two is a finding
//! in one of the spec, the validator and this file.
//!
//! It works in two passes, as the producer does. The first names every
//! declaration with its kind and type parameters, so the second can refer
//! to any of them, forwards included, while it writes members, arms and
//! alias bodies for the position each type stands in. Constants (§6) are
//! put last, beside every member a constant's name is held against, then
//! the structs (§4), of the tuples those passes wrote, and `type
//! interface`s (§4) after them, with what names each.

use std::collections::BTreeMap;

use ts_gen_abi::ir::*;
use ts_gen_abi::key::Keys;
use ts_gen_abi::resolve::{Context, Symbols};
use ts_gen_abi::validate::WELL_KNOWN_SYMBOLS;
use ts_gen_abi::{keyed, union};

use crate::gaps;
use crate::source::{seed_bytes, Source};

const NAMESPACE: &str = "ns";

/// A module's specifier: a host's, or a package's or a path's holding
/// what a protocol name gives a meaning (§19).
const MODULES: [&str; 6] = [
    "node:fuzz",
    "a,b",
    "pkg (x)",
    "<m>",
    "it's \"q\"",
    "./m > n.mjs",
];

/// A map's property names (§13): an identifier, or what the text quotes.
const KEYS: [&str; 9] = [
    "small",
    "a,b",
    "x(y)",
    "<k>",
    "it's",
    "say \"hi\"",
    "a b",
    "a>b",
    "(c",
];

/// A feature's name (§4): any string but the empty one.
const FEATURES: [&str; 6] = ["d1", "kv", "a b", "say \"hi\"", "x/y\\z", "été"];

/// What a deprecation says to use instead.
const NOTES: [&str; 4] = [
    "Use `other` instead.",
    "Two\nlines.",
    "\"quoted\" \\ text",
    " ",
];

pub fn ir(src: &mut Source) -> Ir {
    let mut g = Valid {
        src,
        world: World::default(),
        next: 0,
        no_alias: false,
        at: Within::default(),
        enums_before: None,
        shadow: Vec::new(),
        owner: None,
    };
    g.declare();
    let mut ir = g.fill();
    // The structs are of what the IR's source wrote, so no field names a
    // `type interface`.
    let bytes = seed_bytes(u64::MAX - g.next as u64);
    let structs = Structs::new(&mut Source::new(&bytes), &g.world).declare(&mut ir);
    let bytes = seed_bytes(g.next as u64);
    annotate(&mut Source::new(&bytes), &mut ir.items);
    g.type_level(&mut ir, &structs);
    let drawn = ir.clone();
    let gapped = gapped(&drawn);
    let stating = (&Symbols::new(&drawn), &gapped[..]);
    state(stating, &drawn.items, &mut ir.items, &Context::default());
    ir
}

/// States what `items` state of no ABI (§4): a feature on a declaration
/// and on a member, beside those of what encloses it, and a deprecation
/// on either and on an arm, which one overload has and the next hasn't.
/// Each is drawn from a source of its own, the bytes of the count of
/// names given, so the IR's source is read as it was.
fn annotate(src: &mut Source, items: &mut [Decl]) {
    fn stated(src: &mut Source, meta: &mut Meta, feature: u8) {
        if src.chance(feature) {
            let first = src.below(FEATURES.len());
            let names = (first..=first + src.count(2)).map(|i| FEATURES[i % FEATURES.len()]);
            meta.attrs.feature = names.map(str::to_string).collect();
        }
        if src.chance(40) {
            let note = src.flip().then(|| src.pick(&NOTES).to_string());
            meta.attrs.deprecated = Some(Deprecated { note });
        }
    }
    for d in items {
        match d {
            Decl::Namespace(n) => {
                stated(src, &mut n.meta, 128);
                annotate(src, &mut n.items);
            }
            Decl::Module(m) => {
                stated(src, &mut m.meta, 128);
                annotate(src, &mut m.items);
            }
            Decl::Class(c) => {
                stated(src, &mut c.meta, 64);
                for m in &mut c.members {
                    stated(src, &mut m.meta, 48);
                }
            }
            Decl::Enum(e) => {
                stated(src, &mut e.meta, 64);
                // An arm is there with its enum, so it names no feature.
                for a in &mut e.arms {
                    stated(src, &mut a.meta, 0);
                }
                for m in &mut e.members {
                    stated(src, &mut m.meta, 48);
                }
            }
            Decl::Alias(a) => stated(src, &mut a.meta, 64),
            Decl::Struct(s) => {
                stated(src, &mut s.meta, 64);
                for f in &mut s.fields {
                    stated(src, &mut f.meta, 48);
                }
            }
            Decl::Member(m) => stated(src, &mut m.meta, 48),
        }
    }
}

/// The imports of `ir` with a variant a gap has (§7): a parameter's `?`
/// or `!` over an arm of its enum.
fn gapped(ir: &Ir) -> Vec<*const Member> {
    let keys = Keys::new(ir);
    let gap = |(_, tys): &(String, Vec<Type>)| tys.iter().any(gaps::no_variant);
    let members = keys.members();
    let gapped = members
        .iter()
        .filter(|k| union::variants(&keys, k).iter().any(gap));
    gapped.map(|k| k.member as *const Member).collect()
}

/// States what each keyed member's lookup reads as with its key erased
/// (§13): the one type the map's properties are, else any value. A map's
/// properties are drawn after the members that look them up, as an
/// enum's arms are after the members that take it, so one of `gapped`
/// takes each enum with no empty. This takes nothing from the source.
fn state<'a>(
    (sym, gapped): (&Symbols<'a>, &[*const Member]),
    from: &'a [Decl],
    to: &mut [Decl],
    cx: &Context<'a>,
) {
    let stating = (sym, gapped);
    let member = |m: &'a Member, out: &mut Member, cx: &Context<'a>| {
        let cx = cx.with_tparams(&m.tparams);
        let enums = out
            .params
            .iter_mut()
            .filter(|p| union::enum_path(&p.ty).is_some());
        for p in enums.filter(|_| gapped.contains(&(m as *const Member))) {
            while let Type::Nullable(inner, _) = &p.ty {
                p.ty = (**inner).clone();
            }
        }
        let stated = |t: &Type| match t {
            Type::Index(m, k, None) if keyed::open(t) => {
                let top = match keyed::values(sym, t, &cx).as_deref() {
                    Some([one]) => one.clone(),
                    _ => Type::Any,
                };
                Some(Type::Index(m.clone(), k.clone(), Some(Box::new(top))))
            }
            _ => None,
        };
        for p in &mut out.params {
            p.ty = p.ty.map(&stated);
        }
        out.result = out.result.map(&stated);
    };
    for (d, out) in from.iter().zip(to) {
        match (d, out) {
            (Decl::Namespace(n), Decl::Namespace(out)) => {
                let mut inner = cx.clone();
                inner.namespace.push(&n.name);
                state(stating, &n.items, &mut out.items, &inner);
            }
            (Decl::Module(m), Decl::Module(out)) => {
                let inner = Context {
                    module: Some(&m.spec),
                    ..Context::default()
                };
                state(stating, &m.items, &mut out.items, &inner);
            }
            (Decl::Class(c), Decl::Class(out)) => {
                let inner = cx.with_class(c);
                for (m, out) in c.members.iter().zip(&mut out.members) {
                    member(m, out, &inner);
                }
            }
            (Decl::Enum(e), Decl::Enum(out)) => {
                for (m, out) in e.members.iter().zip(&mut out.members) {
                    member(m, out, cx);
                }
            }
            (Decl::Member(m), Decl::Member(out)) => member(m, out, cx),
            _ => {}
        }
    }
}

/// Where a declaration lives, which is how it's referred to.
#[derive(Clone, Copy, PartialEq)]
enum Home {
    Top,
    Namespace,
    Module,
}

struct ClassSig {
    name: String,
    home: Home,
    kind: ClassKind,
    export: bool,
    tparams: Vec<TypeParam>,
    /// A map: an interface of getters alone, for a key parameter to name
    /// (§13).
    map: bool,
}

#[derive(Clone, Copy, PartialEq)]
enum Shape {
    /// Unit arms with literals, on an `i32` index.
    Literal,
    /// Numeric values on an integer carrier.
    Carrier(Scalar),
    /// Payload arms the bridge can tell apart, one per kind of test (§8).
    Apart,
    /// Payload arms of any types, flattened.
    Payload,
    /// `(Str)` arms ending in a `@fallback`: an enum `throws` can name.
    Error,
}

struct EnumSig {
    name: String,
    home: Home,
    shape: Shape,
    /// The enum this one extends, by index.
    base: Option<usize>,
}

/// What an alias's type is.
#[derive(Clone, Copy, PartialEq)]
enum Body {
    /// A string, a scalar, a sequence, a tuple or a class.
    Value,
    Fn,
    Future,
    /// A function type that reaches the alias itself (§3).
    Rec,
}

struct AliasSig {
    name: String,
    home: Home,
    tparams: usize,
    body: Body,
    /// The empties over its type: a `?`, and a `!`.
    empty: (bool, bool),
}

#[derive(Default)]
struct World {
    module: &'static str,
    classes: Vec<ClassSig>,
    enums: Vec<EnumSig>,
    aliases: Vec<AliasSig>,
    /// The written enums whose arms are one per kind of test, with no
    /// base: each arm derives a variant key of its own under any empty,
    /// so an import's parameter of one has its variants wherever it's
    /// written (§7).
    apart: Vec<usize>,
    /// Each written enum's payloads, its base's too, as a parameter's
    /// arm variant takes one (§7): a lone payload is its type,
    /// several a tuple.
    taken: Vec<Vec<Type>>,
    /// The aliases written so far, by name, but for a recursive one, which
    /// a key spells by its name (§3).
    written: BTreeMap<String, Alias>,
    /// The maps, by class.
    maps: Vec<usize>,
    /// Each instance getter a template can read, with its class.
    getters: Vec<(usize, String)>,
    /// Each alias of a class under an empty, with the class.
    optional: Vec<(usize, usize)>,
    /// Each recursive alias an enum's arm holds, with the enum.
    holders: Vec<(usize, usize)>,
    /// Each class written so far, with the classes it extends, in order.
    filled: Vec<(Class, Vec<usize>)>,
}

impl World {
    /// The name of every declaration.
    fn declared(&self) -> Vec<&String> {
        let classes = self.classes.iter().map(|c| &c.name);
        let enums = self.enums.iter().map(|e| &e.name);
        let aliases = self.aliases.iter().map(|a| &a.name);
        classes.chain(enums).chain(aliases).collect()
    }
}

/// What the type being written is inside.
#[derive(Clone, Copy, Default)]
pub(crate) struct Within {
    /// An array's element.
    pub(crate) element: bool,
    /// A reference's arguments to an alias.
    pub(crate) alias_args: bool,
    /// An alias's body.
    pub(crate) alias_body: bool,
    /// A type parameter's bound, which a reference to its class repeats
    /// as an argument, wherever it stands.
    pub(crate) bound: bool,
}

/// What a type nested in another may be.
#[derive(Clone, Copy, PartialEq)]
enum Slot {
    /// Any value.
    Value,
    /// An array's element: not `unit`.
    Elem,
    /// A type argument: not `buffer`, which has no box.
    Arg,
}

#[derive(Clone, Copy, PartialEq)]
enum Role {
    Import,
    Export,
}

struct Valid<'s, 'a> {
    src: &'s mut Source<'a>,
    world: World,
    next: u32,
    /// Where no alias is named: inside an alias's body, which could
    /// recurse through one, and a type that is no nullable.
    no_alias: bool,
    at: Within,
    /// Inside an enum's payload, the enums it can name: those declared
    /// before it, so that no enum holds itself.
    enums_before: Option<usize>,
    /// The type parameters in scope, which a path of one segment names
    /// before any declaration (§4).
    shadow: Vec<String>,
    /// The class being filled.
    owner: Option<String>,
}

const VEC_ELEMS: [Scalar; 11] = [
    Scalar::U8,
    Scalar::I8,
    Scalar::I16,
    Scalar::U16,
    Scalar::I32,
    Scalar::U32,
    Scalar::I64,
    Scalar::U64,
    Scalar::F16,
    Scalar::F32,
    Scalar::F64,
];

/// An import's parameter is a view at a draw from this on.
const VIEW: usize = 216;

const CARRIERS: [Scalar; 8] = [
    Scalar::U8,
    Scalar::I8,
    Scalar::I16,
    Scalar::U16,
    Scalar::I32,
    Scalar::U32,
    Scalar::I64,
    Scalar::U64,
];

/// The number scalars, which a constant is of (§6).
pub const NUMBERS: [Scalar; 13] = [
    Scalar::I8,
    Scalar::U8,
    Scalar::I16,
    Scalar::U16,
    Scalar::I32,
    Scalar::U32,
    Scalar::I53,
    Scalar::U53,
    Scalar::I64,
    Scalar::U64,
    Scalar::F16,
    Scalar::F32,
    Scalar::F64,
];

/// The numbers at the edges of what a number scalar holds exactly (§6):
/// an integer type's least and greatest, and a float's too, with the
/// least it tells from zero and the greatest it holds a fraction of.
pub fn edges(s: Scalar) -> Vec<Literal> {
    const SAFE: i64 = (1 << 53) - 1;
    let ints = |ns: &[i64]| -> Vec<Literal> { ns.iter().map(|n| Literal::Int(*n)).collect() };
    let doubles = |fs: &[f64]| -> Vec<Literal> {
        let double = |f: &f64| Literal::Float(Float(*f));
        fs.iter().map(double).collect()
    };
    match s {
        Scalar::Bool => Vec::new(),
        Scalar::I53 => ints(&[-SAFE, SAFE]),
        Scalar::U53 => ints(&[0, SAFE]),
        // Its greatest is an integer of under 53 bits, which a number
        // literal spells as one.
        Scalar::F16 => {
            let mut edges = ints(&[-65504, 65504]);
            edges.extend(doubles(&[2f64.powi(-24), 1023.5]));
            edges
        }
        Scalar::F32 => {
            let least = f32::from_bits(1) as f64;
            doubles(&[f32::MIN as f64, f32::MAX as f64, least, 8_388_607.5])
        }
        Scalar::F64 => {
            let least = f64::from_bits(1);
            doubles(&[f64::MIN, f64::MAX, least, 4_503_599_627_370_495.5])
        }
        s => {
            let (min, max) = range(s);
            ints(&[min, max])
        }
    }
}

/// JS globals an error arm can match.
const ERROR_CLASSES: &[&str] = &["TypeError", "RangeError", "DOMException", "SyntaxError"];

fn named(path: Path, args: Vec<Type>) -> Type {
    Type::Named(TypeRef { path, args })
}

/// `t` with each path in it as `path` has it.
fn repathed(t: &Type, path: &dyn Fn(&Path) -> Path) -> Type {
    placed(t, &BTreeMap::new(), path)
}

/// `t` with each type parameter of `args` as its argument, and each other
/// path in it as `path` has it.
fn placed(t: &Type, args: &BTreeMap<String, Type>, path: &dyn Fn(&Path) -> Path) -> Type {
    let list = |ts: &[Type]| ts.iter().map(|t| placed(t, args, path)).collect();
    t.map(&|t| match t {
        Type::Named(r) => {
            let arg = match r.path.segments.as_slice() {
                [name] if r.path.base == Base::Lexical && r.args.is_empty() => args.get(name),
                _ => None,
            };
            Some(match arg {
                Some(arg) => arg.clone(),
                None => named(path(&r.path), list(&r.args)),
            })
        }
        Type::Future(value, error) => Some(Type::Future(
            Box::new(placed(value, args, path)),
            path(error),
        )),
        Type::Fn(f) => Some(Type::Fn(Box::new(FnType {
            params: list(&f.params),
            rest: f.rest,
            result: placed(&f.result, args, path),
            throws: f.throws.as_ref().map(path),
        }))),
        _ => None,
    })
}

/// The property of an instance a member is (§4): its symbol's, or its JS
/// name. A static and a constructor are none.
fn slot(m: &Member) -> Option<String> {
    if m.is_static || matches!(m.kind, MemberKind::New(_)) {
        return None;
    }
    let js = &m.meta.attrs.js;
    match js.symbol() {
        Some(symbol) => Some(format!("@@{symbol}")),
        None => js.rename().or(m.kind.name()).map(str::to_string),
    }
}

/// `m`, a member of an interface, as a class implementing it declares it:
/// [`placed`]. A type parameter of its own that takes a declaration's name
/// is `M`, which no argument names.
fn conformed(m: &Member, args: &BTreeMap<String, Type>, path: &dyn Fn(&Path) -> Path) -> Member {
    let (mut m, mut args) = (m.clone(), args.clone());
    for p in &mut m.tparams {
        if p.name != "M" && p.name != "K" {
            args.insert(
                std::mem::replace(&mut p.name, "M".into()),
                Type::named(["M"]),
            );
        }
    }
    let place = |t: &Type| placed(t, &args, path);
    for p in &mut m.tparams {
        p.bound = p.bound.take().map(|b| match b {
            Bound::Subtype(t) => Bound::Subtype(place(&t)),
            Bound::KeyOf(t) => Bound::KeyOf(place(&t)),
            Bound::In(ts) => Bound::In(ts.iter().map(place).collect()),
        });
        p.default = p.default.as_ref().map(place);
    }
    for p in &mut m.params {
        p.ty = place(&p.ty);
    }
    m.result = place(&m.result);
    m.throws = m.throws.as_ref().map(path);
    m
}

/// Whether an export can be `m`, which was written as an import: it has no
/// view and no `@once` callback, its template reads through no parameter
/// (§7), and it is no element access.
fn incoming(m: &Member) -> bool {
    let view = |t: &Type| {
        let mut view = false;
        t.walk(&mut |t| view |= matches!(t, Type::View { .. }));
        view
    };
    let through = |e: &Expr| matches!(e, Expr::Ref { path, .. } if path.len() > 1);
    let outgoing = |p: &Param| p.once || p.unshared || view(&p.ty);
    let template = m.meta.attrs.js.args();
    let element = |e: &JsEntry| matches!(e, JsEntry::Index | JsEntry::Delete);
    !m.params.iter().any(outgoing)
        && !template.is_some_and(|es| es.iter().any(through))
        && !m.meta.attrs.js.iter().any(element)
}

fn meta() -> Meta {
    Meta::default()
}

/// An interface of no members.
fn interface(name: String) -> Class {
    Class {
        meta: meta(),
        kind: ClassKind::Interface,
        type_level: false,
        export: false,
        name,
        tparams: Vec::new(),
        extends: Vec::new(),
        implements: Vec::new(),
        assoc: Vec::new(),
        members: Vec::new(),
    }
}

fn param(name: &str, ty: Type) -> Param {
    Param {
        name: name.into(),
        ty,
        once: false,
        unshared: false,
        rest: false,
        span: Span::default(),
    }
}

const DOCS: &[&str] = &[
    "A value.",
    "Two\nlines.",
    "",
    "  indented",
    "`code` and \"quotes\"",
];

fn js(entries: Vec<JsEntry>) -> Meta {
    Meta {
        attrs: Attrs {
            js: entries,
            ..Attrs::default()
        },
        ..Meta::default()
    }
}

impl Valid<'_, '_> {
    fn fresh(&mut self, prefix: &str) -> String {
        self.next += 1;
        format!("{prefix}{}", self.next)
    }

    fn home(&mut self) -> Home {
        match self.src.below(6) {
            0..=3 => Home::Top,
            4 => Home::Namespace,
            _ => Home::Module,
        }
    }

    /// The path to a declaration `name` at `home`, from anywhere.
    fn path(&self, home: Home, name: &str) -> Path {
        match home {
            // A type parameter of the name is nearer (§4), so the path is
            // written from the root.
            Home::Top if self.shadow.iter().any(|s| s == name) => Path::rooted([name]),
            Home::Top => Path::new([name]),
            Home::Namespace => Path::new([NAMESPACE, name]),
            Home::Module => Path::in_module(self.world.module, [name]),
        }
    }

    /// Pass 1: every declaration's name, kind and type parameters.
    fn declare(&mut self) {
        self.world.module = match self.src.chance(64) {
            false => MODULES[0],
            true => self.src.pick(&MODULES[1..]),
        };
        for _ in 0..self.src.count(4) {
            let (shape, base) = self.enum_shape();
            let sig = EnumSig {
                name: self.fresh("E"),
                home: self.home(),
                shape,
                base,
            };
            self.world.enums.push(sig);
        }
        for _ in 0..self.src.count(3) {
            let body = match self.src.below(8) {
                0..=3 => Body::Value,
                4 | 5 => Body::Fn,
                6 => Body::Future,
                _ => Body::Rec,
            };
            // A recursive alias is a function type itself (§3).
            let empty = match (body, self.src.below(8)) {
                (Body::Rec, _) | (_, 0..=4) => (false, false),
                (_, 5) => (true, false),
                (_, 6) => (false, true),
                _ => (true, true),
            };
            let sig = AliasSig {
                name: self.fresh("A"),
                home: self.home(),
                tparams: match body {
                    Body::Rec => 0,
                    _ => self.src.count(1),
                },
                body,
                empty,
            };
            self.world.aliases.push(sig);
        }
        for _ in 0..self.src.count(4) {
            let kind = match self.src.flip() {
                false => ClassKind::Class,
                true => ClassKind::Interface,
            };
            let export = kind == ClassKind::Class && self.src.chance(40);
            // An exported class is the language's own: it's declared at the
            // top level, and JS can't name its type arguments (§13, §17).
            let home = if export { Home::Top } else { self.home() };
            let tparams = if export { Vec::new() } else { self.tparams() };
            let name = self.fresh("C");
            self.world.classes.push(ClassSig {
                name,
                home,
                kind,
                export,
                tparams,
                map: false,
            });
        }
        if self.src.chance(64) {
            self.world.maps.push(self.world.classes.len());
            let sig = ClassSig {
                name: self.fresh("C"),
                home: self.home(),
                kind: ClassKind::Interface,
                export: false,
                tparams: Vec::new(),
                map: true,
            };
            self.world.classes.push(sig);
        }
    }

    /// The name of a declaration, for a type parameter to take: a path of
    /// one segment then names the parameter (§4).
    fn shadowing(&mut self) -> Option<String> {
        if !self.src.chance(24) {
            return None;
        }
        let names = self.world.declared();
        match names.is_empty() {
            true => None,
            false => Some(self.src.pick(&names).to_string()),
        }
    }

    /// A new enum's shape, its own or the shape of an earlier enum it
    /// extends.
    fn enum_shape(&mut self) -> (Shape, Option<usize>) {
        let earlier = self.world.enums.len();
        if earlier > 0 && self.src.chance(64) {
            let base = self.src.below(earlier);
            let shape = self.world.enums[base].shape;
            // A carrier enum's values are an open set already.
            if !matches!(shape, Shape::Carrier(_)) {
                return (shape, Some(base));
            }
        }
        let shape = match self.src.below(5) {
            0 => Shape::Literal,
            1 => Shape::Carrier(*self.src.pick(&CARRIERS)),
            2 => Shape::Apart,
            3 => Shape::Payload,
            _ => Shape::Error,
        };
        (shape, None)
    }

    /// Type parameters of a class being declared, bounded only by what's
    /// already declared.
    fn tparams(&mut self) -> Vec<TypeParam> {
        let mut names: Vec<String> = Vec::new();
        for plain in &["T", "U"][..self.src.count(2)] {
            let taken = self.shadowing().filter(|n| !names.contains(n));
            names.push(taken.unwrap_or(plain.to_string()));
        }
        self.shadow = names.clone();
        let params = names
            .into_iter()
            .map(|name| {
                let bound = match self.src.below(5) {
                    0 | 1 => None,
                    2 => Some(Bound::Subtype(Type::Any)),
                    3 if !self.world.classes.is_empty() => {
                        let c = self.src.below(self.world.classes.len());
                        // An alias's body can take the bound as its
                        // argument, so it names no alias.
                        let outer = (self.at.bound, self.no_alias);
                        (self.at.bound, self.no_alias) = (true, true);
                        let bound = self.class_ref(c, &[]);
                        (self.at.bound, self.no_alias) = outer;
                        Some(Bound::Subtype(bound))
                    }
                    _ => Some(Bound::In(match self.src.below(3) {
                        0 => vec![Type::StrBox, Type::Scalar(Scalar::F64)],
                        1 => vec![Type::Str, Type::Scalar(Scalar::U8), Type::Any],
                        _ => vec![Type::ScalarBox(Scalar::U32)],
                    })),
                };
                let default = match (&bound, self.src.chance(64)) {
                    (_, false) => None,
                    (Some(Bound::In(set)), _) => Some(self.src.pick(set).clone()),
                    (Some(Bound::Subtype(t)), _) => Some(t.clone()),
                    (_, _) => Some(Type::Unit),
                };
                TypeParam {
                    name,
                    bound,
                    default,
                }
            })
            .collect();
        self.shadow.clear();
        params
    }

    /// The arguments a reference to class `c` gives: one per parameter,
    /// each inside its bound.
    fn class_ref(&mut self, c: usize, scope: &[String]) -> Type {
        let bounds: Vec<Option<Bound>> = self.world.classes[c]
            .tparams
            .iter()
            .map(|p| p.bound.clone())
            .collect();
        let args = bounds
            .into_iter()
            .map(|b| match b {
                Some(Bound::In(set)) => self.src.pick(&set).clone(),
                Some(Bound::Subtype(Type::Any)) => self.object(scope),
                Some(Bound::Subtype(t)) => self.rescoped(&t),
                _ => self.nested(Slot::Arg, scope, 1),
            })
            .collect();
        let sig = &self.world.classes[c];
        named(self.path(sig.home, &sig.name), args)
    }

    /// `t`, written where no type parameter is in scope, as it's named
    /// from here: past a type parameter of a declaration's name (§4).
    fn rescoped(&self, t: &Type) -> Type {
        repathed(t, &|p| match p.segments.as_slice() {
            [name] if p.base == Base::Lexical && self.shadow.contains(name) => {
                Path::rooted([name.as_str()])
            }
            _ => p.clone(),
        })
    }

    /// A type every position takes and no rule singles out: not `unit`,
    /// `buffer` or a nullable, and so no alias, which can be one.
    fn object(&mut self, scope: &[String]) -> Type {
        match self.src.below(4) {
            0 => Type::Any,
            1 => Type::StrBox,
            2 => Type::Scalar(*self.src.pick(&Scalar::ALL)),
            _ => {
                let outer = std::mem::replace(&mut self.no_alias, true);
                let t = self.reference(scope).unwrap_or(Type::Str);
                self.no_alias = outer;
                t
            }
        }
    }

    /// A carrier enum (§8), which the bridge tests as its number.
    fn carrier(&mut self) -> Option<Type> {
        let upto = self.enums_before.unwrap_or(self.world.enums.len());
        let carriers: Vec<usize> = (0..upto)
            .filter(|&e| matches!(self.world.enums[e].shape, Shape::Carrier(_)))
            .collect();
        if carriers.is_empty() {
            return None;
        }
        let e = &self.world.enums[*self.src.pick(&carriers)];
        Some(named(self.path(e.home, &e.name), Vec::new()))
    }

    /// A type that is one value or a plain reference in every position:
    /// what an alias's function type takes, and a map's property is.
    fn simple(&mut self, scope: &[String]) -> Type {
        match self.src.below(8) {
            0 => Type::Str,
            1 => Type::Scalar(*self.src.pick(&Scalar::ALL)),
            2 => Type::StrBox,
            3 => Type::Any,
            4 => Type::Array(Box::new(Type::Str)),
            5 if !self.world.classes.is_empty() => {
                let c = self.src.below(self.world.classes.len());
                self.class_ref(c, scope)
            }
            6 => self.carrier().unwrap_or(Type::Scalar(Scalar::Bool)),
            7 if !scope.is_empty() => Type::named([scope[0].as_str()]),
            _ => Type::Scalar(Scalar::F64),
        }
    }

    /// Whether no alias is named here.
    fn no_alias(&self) -> bool {
        self.no_alias || gaps::no_alias(self.at)
    }

    /// A reference to an alias, where one can be named.
    fn alias(&mut self, scope: &[String]) -> Option<Type> {
        if self.no_alias() || self.world.aliases.is_empty() {
            return None;
        }
        let a = self.src.below(self.world.aliases.len());
        Some(self.alias_ref(a, scope))
    }

    fn alias_ref(&mut self, a: usize, scope: &[String]) -> Type {
        let n = self.world.aliases[a].tparams;
        let outer = std::mem::replace(&mut self.at.alias_args, true);
        let args = (0..n).map(|_| self.nested(Slot::Arg, scope, 1)).collect();
        self.at.alias_args = outer;
        let a = &self.world.aliases[a];
        named(self.path(a.home, &a.name), args)
    }

    /// A reference to a declaration or a type parameter in scope.
    fn reference(&mut self, scope: &[String]) -> Option<Type> {
        let (classes, enums, aliases) = (
            self.world.classes.len(),
            self.enums_before.unwrap_or(self.world.enums.len()),
            match self.no_alias() {
                true => 0,
                false => self.world.aliases.len(),
            },
        );
        let total = classes + enums + aliases + scope.len();
        if total == 0 {
            return None;
        }
        let i = self.src.below(total);
        let mut t = self.reference_to(i, classes, enums, aliases, scope);
        // `.A` is `A` from the top level, which is where a lexical path to
        // a top-level or namespaced declaration ends up anyway.
        if let Type::Named(r) = &mut t {
            let declared = i < classes + enums + aliases;
            if declared && r.path.base == Base::Lexical && self.src.chance(24) {
                r.path.base = Base::Root;
            }
        }
        Some(t)
    }

    fn reference_to(
        &mut self,
        i: usize,
        classes: usize,
        enums: usize,
        aliases: usize,
        scope: &[String],
    ) -> Type {
        if i < classes {
            self.class_ref(i, scope)
        } else if i < classes + enums {
            let e = &self.world.enums[i - classes];
            let payload = matches!(e.shape, Shape::Payload | Shape::Apart);
            if payload && gaps::no_payload_enum(self.at) {
                return Type::Str;
            }
            named(self.path(e.home, &e.name), Vec::new())
        } else if i < classes + enums + aliases {
            self.alias_ref(i - classes - enums, scope)
        } else {
            Type::named([scope[i - classes - enums - aliases].as_str()])
        }
    }

    fn leaf(&mut self, slot: Slot, scope: &[String]) -> Type {
        match self.src.below(14) {
            0 => Type::Str,
            1 | 2 => Type::Scalar(*self.src.pick(&Scalar::ALL)),
            3 => Type::Any,
            4 => Type::ScalarBox(*self.src.pick(&Scalar::ALL)),
            5 => Type::StrBox,
            6 => Type::BigInt,
            7 => Type::BigIntBox,
            8 if slot != Slot::Arg => Type::Buffer,
            9 if slot != Slot::Elem && !gaps::no_unit(self.at) => Type::Unit,
            10 => Type::UnitBox,
            12 => match self.carrier() {
                Some(t) => t,
                None => self.reference(scope).unwrap_or(Type::Str),
            },
            _ => self.reference(scope).unwrap_or(Type::Str),
        }
    }

    /// A type valid nested in another, and so in every position.
    fn nested(&mut self, slot: Slot, scope: &[String], depth: u32) -> Type {
        if depth == 0 {
            return self.leaf(slot, scope);
        }
        let d = depth - 1;
        match self.src.below(17) {
            0..=6 => self.leaf(slot, scope),
            7 => Type::Vec(Box::new(Type::Scalar(*self.src.pick(&VEC_ELEMS)))),
            8 => Type::VecBox(Box::new(Type::Scalar(*self.src.pick(&VEC_ELEMS)))),
            9 | 10 => {
                let boxed = self.src.flip();
                let outer = std::mem::replace(&mut self.at.element, true);
                let elem = Box::new(self.nested(Slot::Elem, scope, d));
                self.at.element = outer;
                match boxed {
                    false => Type::Array(elem),
                    true => Type::ArrBox(elem),
                }
            }
            11 => {
                let elems = (0..1 + self.src.count(2))
                    .map(|_| self.nested(Slot::Value, scope, d))
                    .collect();
                match self.src.flip() {
                    false => Type::Tuple(elems),
                    true => Type::TupleBox(elems),
                }
            }
            12 => self.future(scope, d),
            13 => Type::Fn(Box::new(self.function(scope, d))),
            14 | 15 => self.nullable(slot, scope, d),
            _ => match self.alias(scope) {
                Some(t) => t,
                None => self.leaf(slot, scope),
            },
        }
    }

    /// `T?`, `T!` or `T?!`, of a `T` that isn't `unit` or itself nullable.
    fn nullable(&mut self, slot: Slot, scope: &[String], depth: u32) -> Type {
        let mut inner = self.nested(slot, scope, depth);
        while let Type::Nullable(t, _) = inner {
            inner = *t;
        }
        if inner == Type::Unit {
            inner = Type::Str;
        }
        let param = |t: &Type| matches!(t, Type::Named(r) if r.args.is_empty() && scope.contains(&r.path.segments[0]));
        if gaps::param_takes_no_empty(self.at, param(&inner)) {
            return inner;
        }
        match self.src.below(4) {
            0 if !gaps::no_both_empties(&inner) => {
                Type::Nullable(Box::new(Type::Nullable(Box::new(inner), false)), true)
            }
            1 => Type::Nullable(Box::new(inner), true),
            _ => Type::Nullable(Box::new(inner), false),
        }
    }

    fn future(&mut self, scope: &[String], depth: u32) -> Type {
        let value = match self.src.below(6) {
            0 => Type::Never,
            1 => Type::Unit,
            _ => self.nested(Slot::Value, scope, depth),
        };
        Type::Future(Box::new(value), self.rejects())
    }

    /// A future's `E`: what it rejects with, or `never` (§16).
    fn rejects(&mut self) -> Path {
        match self.raises() {
            (0, _) => Path::never(),
            (_, error) => error.unwrap_or_else(Path::err),
        }
    }

    fn function(&mut self, scope: &[String], depth: u32) -> FnType {
        let mut params: Vec<Type> = (0..self.src.count(3))
            .map(|_| self.nested(Slot::Value, scope, depth))
            .collect();
        let rest = self.src.chance(32);
        if rest {
            let elem = Box::new(self.nested(Slot::Elem, scope, depth));
            params.push(match self.src.flip() {
                false => Type::Array(elem),
                true => Type::ArrBox(elem),
            });
        }
        let result = self.result(scope, depth);
        let throws = self.throws();
        FnType {
            params,
            rest,
            result,
            throws,
        }
    }

    /// `None`, the built-in `err`, or an enum `throws` can name.
    fn throws(&mut self) -> Option<Path> {
        self.raises().1
    }

    /// An error or none, and the draw that chose it.
    fn raises(&mut self) -> (usize, Option<Path>) {
        let errors: Vec<Path> = self
            .world
            .enums
            .iter()
            .filter(|e| e.shape == Shape::Error)
            .map(|e| self.path(e.home, &e.name))
            .collect();
        let draw = self.src.below(6);
        let error = match draw {
            0..=2 => None,
            3 => Some(Path::err()),
            _ if errors.is_empty() => Some(Path::err()),
            _ => Some(self.src.pick(&errors).clone()),
        };
        (draw, error)
    }

    fn result(&mut self, scope: &[String], depth: u32) -> Type {
        match self.src.below(8) {
            0 => Type::Unit,
            1 => Type::Never,
            _ => self.nested(Slot::Value, scope, depth),
        }
    }

    /// The type of a parameter of a member in `role`, and what the draw
    /// of an import's leaves over. An import's own parameter can be a
    /// view, 40 draws in 256, which nothing else can.
    fn param_type(&mut self, role: Role, scope: &[String]) -> (Type, usize) {
        let draw = match role {
            Role::Import => self.src.byte() as usize,
            Role::Export => 0,
        };
        if draw >= VIEW {
            let elem = Box::new(Type::Scalar(*self.src.pick(&VEC_ELEMS)));
            let view = match self.src.below(5) {
                0 => Type::View {
                    mutable: false,
                    elem: Box::new(Type::Buffer),
                },
                1 | 2 => Type::View {
                    mutable: self.src.flip(),
                    elem,
                },
                _ => {
                    let view = Type::View {
                        mutable: self.src.flip(),
                        elem,
                    };
                    Type::Nullable(Box::new(view), false)
                }
            };
            return (view, 0);
        }
        (self.nested(Slot::Value, scope, 3), draw)
    }

    /// A payload enum for an import's parameter to take (§7), under
    /// either empty, by what the draw of the type it replaces left over,
    /// so that no other draw moves: one draw in eight.
    fn taken(&self, spare: usize) -> Option<Type> {
        if spare % 16 < 14 {
            return None;
        }
        let spare = spare / 16;
        let payloads = |e: &usize| !self.world.taken[*e].is_empty();
        let taken: Vec<usize> = (0..self.world.taken.len()).filter(payloads).collect();
        let e = &self.world.enums[*taken.get(spare / 4 % taken.len().max(1))?];
        let mut ty = named(self.path(e.home, &e.name), Vec::new());
        if spare % 2 == 1 {
            ty = Type::Nullable(Box::new(ty), false);
        }
        if spare / 2 % 2 == 1 {
            ty = Type::Nullable(Box::new(ty), true);
        }
        Some(ty)
    }

    fn params(&mut self, role: Role, scope: &[String], max: usize) -> Vec<Param> {
        (0..self.src.count(max))
            .map(|i| {
                let (mut ty, spare) = self.param_type(role, scope);
                let callback = matches!(&ty, Type::Fn(_))
                    || matches!(&ty, Type::Nullable(t, _) if matches!(**t, Type::Fn(_)));
                let view = matches!(ty, Type::View { .. });
                let mut taken = false;
                if role == Role::Import && !self.world.apart.is_empty() && self.src.chance(32) {
                    let e = &self.world.enums[*self.src.pick(&self.world.apart)];
                    ty = named(self.path(e.home, &e.name), Vec::new());
                    if self.src.flip() {
                        ty = Type::Nullable(Box::new(ty), self.src.flip());
                    }
                    taken = true;
                }
                let mut once = role == Role::Import && callback && !taken && self.src.chance(64);
                let unshared = view && !taken && self.src.chance(64);
                if let Some(taken) = self.taken(spare).filter(|_| !taken) {
                    (ty, once) = (taken, false);
                }
                Param {
                    name: format!("p{i}"),
                    ty,
                    once,
                    unshared,
                    rest: false,
                    span: Span::default(),
                }
            })
            .collect()
    }

    /// `@js(args = (...))` over `params`: each once, in any order, among
    /// constants, with the rest parameter spread last.
    fn args(&mut self, params: &[Param]) -> Vec<Expr> {
        let mut elems: Vec<Expr> = params.iter().map(|p| Expr::name(&p.name)).collect();
        let spread = match params.last() {
            Some(p) if p.rest => {
                elems.pop();
                Some(Expr::Spread(p.name.clone()))
            }
            _ => None,
        };
        for i in (1..elems.len()).rev() {
            elems.swap(i, self.src.below(i + 1));
        }
        for _ in 0..self.src.count(2) {
            let at = self.src.below(elems.len() + 1);
            let constant = match self.src.below(5) {
                0 => Expr::Undefined,
                1 => Expr::Lit(Literal::Null),
                2 => Expr::Lit(Literal::Bool(self.src.flip())),
                3 => Expr::Lit(Literal::Int(self.src.byte() as i64 - 128)),
                _ => Expr::Lit(Literal::Str(self.fresh("k"))),
            };
            elems.insert(at, constant);
        }
        elems.extend(spread);
        elems
    }

    /// The type of a parameter a template reads a property of (§7): a
    /// class, plain, under an empty, or under an alias's.
    fn through(&mut self, c: usize, scope: &[String]) -> Type {
        let optional = self.world.optional.iter().find(|(_, class)| *class == c);
        let alias = optional.map(|(a, _)| *a);
        let under = |t, null| Type::Nullable(Box::new(t), null);
        match (self.src.below(4), alias) {
            (0, _) => self.class_ref(c, scope),
            (1, _) => under(self.class_ref(c, scope), false),
            (2, _) | (_, None) => under(self.class_ref(c, scope), true),
            (_, Some(a)) => self.alias_ref(a, scope),
        }
    }

    /// A member keyed by a map's property (§13):
    /// `read<K in keyof M>(key: K): M[K]`.
    fn keyed(&mut self, kind: MemberKind, scope: &[String]) -> Member {
        let outer = std::mem::replace(&mut self.shadow, scope.to_vec());
        let map = *self.src.pick(&self.world.maps);
        let map = self.class_ref(map, scope);
        self.shadow = outer;
        self.keyed_by(map, kind)
    }

    /// [`Valid::keyed`], by a property of `map`.
    fn keyed_by(&mut self, map: Type, kind: MemberKind) -> Member {
        let key = Type::named(["K"]);
        let index = Type::Index(Box::new(map.clone()), Box::new(key.clone()), None);
        let mut params = vec![param("key", key.clone())];
        // The key is a value's type only here, where a variant gives it a
        // literal type: in a callback and in a tuple too.
        match self.src.below(6) {
            0 => {}
            1 => params.push(param("value", index.clone())),
            2 => {
                let handler = FnType {
                    params: vec![index.clone()],
                    rest: false,
                    result: match self.src.flip() {
                        false => Type::Unit,
                        true => key.clone(),
                    },
                    throws: None,
                };
                params.push(param("handler", Type::Fn(Box::new(handler))));
            }
            3 => {
                let handler = FnType {
                    params: vec![key.clone(), index.clone()],
                    rest: false,
                    result: Type::Unit,
                    throws: None,
                };
                params.push(param("each", Type::Fn(Box::new(handler))));
            }
            4 => {
                let entry = vec![key.clone(), index.clone()];
                params.push(param("entry", Type::Tuple(entry)));
            }
            _ if gaps::no_key_element() => {}
            _ => params.push(param("keys", Type::Array(Box::new(key.clone())))),
        }
        let result = match self.src.below(5) {
            0 => index,
            1 => Type::Unit,
            2 => Type::Future(Box::new(index), Path::err()),
            3 => key,
            _ => Type::Future(Box::new(key), Path::err()),
        };
        Member {
            meta: meta(),
            export: false,
            is_static: false,
            kind,
            tparams: vec![TypeParam {
                name: "K".into(),
                bound: Some(Bound::KeyOf(map)),
                default: None,
            }],
            params,
            result,
            throws: None,
        }
    }

    /// An overload of `m` (§7): the same member, keyed apart by a first
    /// parameter whose test the bridge tells from the other's, as an
    /// export's dispatch has to.
    fn overload(&mut self, m: &mut Member) -> Option<Member> {
        let plain = matches!(m.kind, MemberKind::Method(_)) && m.tparams.is_empty();
        if !plain || !self.src.chance(32) {
            return None;
        }
        let mut tests = [0, 1, 2, 3, 4];
        for i in (1..tests.len()).rev() {
            tests.swap(i, self.src.below(i + 1));
        }
        let mut other = m.clone();
        for (m, test) in [(&mut *m, tests[0]), (&mut other, tests[1])] {
            let ty = match test {
                0 => Type::Str,
                1 => match self.carrier() {
                    Some(e) if self.src.flip() => e,
                    _ => Type::Scalar(*self.src.pick(&[Scalar::U8, Scalar::I32, Scalar::F64])),
                },
                2 => Type::Scalar(Scalar::Bool),
                3 => Type::Vec(Box::new(Type::Scalar(*self.src.pick(&VEC_ELEMS)))),
                _ => Type::Array(Box::new(Type::Str)),
            };
            m.params.insert(0, param("d", ty));
            // A template names each parameter, so the default one stands.
            m.meta.attrs.js.retain(|e| !matches!(e, JsEntry::Args(_)));
        }
        Some(other)
    }

    fn member(&mut self, kind: MemberKind, role: Role, scope: &[String]) -> Member {
        let method = matches!(kind, MemberKind::Method(_));
        if method && !self.world.maps.is_empty() && self.src.chance(32) {
            return self.keyed(kind, scope);
        }
        let (tparams, mut scope) = match (&kind, self.src.chance(32)) {
            (MemberKind::Method(_), true) => {
                let taken = self.shadowing().filter(|n| !scope.contains(n));
                let m = TypeParam {
                    name: taken.unwrap_or("M".into()),
                    bound: None,
                    default: None,
                };
                (vec![m], scope.to_vec())
            }
            _ => (Vec::new(), scope.to_vec()),
        };
        scope.extend(tparams.iter().map(|p| p.name.clone()));
        let outer = std::mem::replace(&mut self.shadow, scope.clone());
        let (mut params, result) = match &kind {
            MemberKind::Method(_) => (self.params(role, &scope, 3), self.result(&scope, 3)),
            MemberKind::Get(_) => {
                let value = match self.result(&scope, 3) {
                    Type::Unit | Type::Never => Type::Str,
                    t => t,
                };
                (Vec::new(), value)
            }
            MemberKind::Set(_) => {
                let mut params = self.params(role, &scope, 1);
                if params.is_empty() {
                    params.push(param("value", Type::Str));
                }
                (params, Type::Unit)
            }
            MemberKind::New(_) => (self.params(role, &scope, 3), Type::Unit),
            MemberKind::Const(_, value) => (Vec::new(), Type::Scalar(self.holding(value))),
        };
        // A parameter the call reads a property of, and doesn't pass (§7).
        let mut through = None;
        let callable = matches!(kind, MemberKind::Method(_) | MemberKind::New(_));
        let outgoing = role == Role::Import && callable && !self.world.getters.is_empty();
        if outgoing && self.src.chance(24) {
            let (c, getter) = self.src.pick(&self.world.getters).clone();
            let ty = self.through(c, &scope);
            params.push(param("o", ty));
            through = Some(Expr::Ref {
                path: vec!["o".into(), getter],
                call: None,
            });
        }
        // The last parameter of a call, a sequence, is a rest parameter.
        if let (true, None, Some(last)) = (callable, &through, params.last_mut()) {
            let sequence = matches!(last.ty, Type::Array(_) | Type::Vec(_));
            last.rest = sequence && self.src.flip();
        }
        let mut entries = Vec::new();
        // A constructor has no name, and a constant no call to rename.
        let renamed = self.src.chance(24);
        if renamed && !matches!(kind, MemberKind::New(_) | MemberKind::Const(..)) {
            entries.push(JsEntry::Name(self.fresh("js")));
        }
        if through.is_some() || !params.is_empty() && self.src.chance(40) {
            let passed = &params[..params.len() - usize::from(through.is_some())];
            let mut elems = match kind {
                // A setter assigns its one value.
                MemberKind::Set(_) => vec![Expr::name(&params[0].name)],
                _ => self.args(passed),
            };
            if let Some(read) = through {
                let spread = matches!(elems.last(), Some(Expr::Spread(_)));
                let at = self.src.below(elems.len() + 1 - usize::from(spread));
                elems.insert(at, read);
            }
            entries.push(JsEntry::Args(elems));
        }
        let mut meta = js(entries);
        if self.src.chance(24) {
            meta.doc = Some(self.src.pick(DOCS).to_string());
        }
        let throws = match kind {
            MemberKind::Const(..) => None,
            _ => self.throws(),
        };
        self.shadow = outer;
        Member {
            meta,
            export: false,
            is_static: false,
            kind,
            tparams,
            params,
            result,
            throws,
        }
    }

    /// Makes a plain method of an imported class element access (§6),
    /// one in four: `o[k]`, `o[k] = v` or `delete o[k]`, by a string or
    /// an index, of the result or the first parameter it had, and gives
    /// its overload by the other key at times. It has a key in place of a
    /// JS name and makes no call, so it keeps no other entry. Which it is
    /// goes by the names given so far, and takes nothing from the source.
    fn element(&mut self, m: &mut Member) -> Option<Member> {
        let plain = matches!(m.kind, MemberKind::Method(_)) && m.tparams.is_empty();
        let n = self.next as usize;
        if !plain || !n.is_multiple_of(4) {
            return None;
        }
        let mut keys = [Type::Str, Type::Scalar(Scalar::U32)];
        keys.rotate_left(n / 4 % 2);
        let [key, other] = keys;
        let value = m.params.drain(..).next();
        m.params.push(param("key", key));
        let entry = match n / 8 % 3 {
            // A read that returns nothing is a read still.
            0 => JsEntry::Index,
            1 => {
                let value = value.unwrap_or(param("value", Type::Str));
                m.params.push(Param {
                    rest: false,
                    ..value
                });
                m.result = Type::Unit;
                JsEntry::Index
            }
            _ => {
                m.result = Type::Unit;
                JsEntry::Delete
            }
        };
        m.meta.attrs.js = vec![entry];
        (n / 24 % 2 == 1).then(|| {
            let mut overload = m.clone();
            overload.params[0].ty = other;
            overload
        })
    }

    /// A number: any integer, a fraction, a double past the integers of
    /// 53 bits, or an edge of a number scalar.
    fn number(&mut self) -> Literal {
        const DOUBLES: [f64; 4] = [-0.1, 9_007_199_254_740_992.0, 1e21, -1e300];
        match self.src.below(8) {
            0 | 1 => Literal::Int(self.src.i64()),
            2 => Literal::Float(Float(self.src.byte() as f64 - 128.5)),
            3 => Literal::Float(Float(*self.src.pick(&DOUBLES))),
            _ => {
                let s = *self.src.pick(&NUMBERS);
                self.src.pick(&edges(s)).clone()
            }
        }
    }

    /// A number scalar that holds `value` exactly (§6): one it's an edge
    /// of, as often as not. An integer is an `i64` and any other number
    /// an `f64`, so one does.
    fn holding(&mut self, value: &Literal) -> Scalar {
        let of = |holds: &dyn Fn(Scalar) -> bool| -> Vec<Scalar> {
            NUMBERS.into_iter().filter(|s| holds(*s)).collect()
        };
        let edge = of(&|s| edges(s).contains(value));
        match (edge.is_empty(), self.src.flip()) {
            (false, true) => *self.src.pick(&edge),
            _ => *self.src.pick(&of(&|s| s.holds(value))),
        }
    }

    /// A constant's name: its own, one the text quotes, a keyword, or
    /// what a type or a member beside it is named, where that is no
    /// property of `beside` (§6) and no type of `types`.
    fn constant_name(&mut self, beside: &[&Member], types: &[&str], is_static: bool) -> String {
        const WORDS: [&str; 4] = ["const", "static", "new", "MAX_VALUE"];
        let js = |m: &Member| {
            m.meta
                .attrs
                .js
                .rename()
                .or(m.kind.name())
                .map(str::to_string)
        };
        let name = match self.src.below(8) {
            0..=3 => None,
            4 => Some(self.src.pick(&KEYS).to_string()),
            5 => Some(self.src.pick(&WORDS).to_string()),
            6 => {
                let declared = self.world.declared();
                (!declared.is_empty()).then(|| self.src.pick(&declared).to_string())
            }
            _ => (!beside.is_empty())
                .then(|| *self.src.pick(beside))
                .and_then(js),
        };
        let property = |m: &Member| {
            let held = matches!(
                m.kind,
                MemberKind::Const(..) | MemberKind::Get(_) | MemberKind::Set(_)
            );
            held && m.is_static == is_static && m.meta.attrs.js.symbol().is_none()
        };
        let free = |name: &String| {
            let taken = |m: &&Member| property(m) && js(m).as_ref() == Some(name);
            !beside.iter().any(taken) && !types.contains(&name.as_str())
        };
        match name.filter(free) {
            Some(name) => name,
            None => self.fresh("k"),
        }
    }

    /// A constant beside `beside` (§6): a value, with no call to give
    /// attributes or a `throws`.
    fn constant(&mut self, beside: &[&Member], types: &[&str], is_static: bool) -> Member {
        let name = self.constant_name(beside, types, is_static);
        let value = self.number();
        let mut m = self.member(MemberKind::Const(name, value), Role::Import, &[]);
        m.is_static = is_static;
        m
    }

    /// Pass 3: the constants of `items`, the declarations of `home`. A
    /// class, an interface and an enum have theirs as statics, and the
    /// rest are values of the container. What is exported has none (§6):
    /// a constant is nothing the language provides. Gives the names of
    /// the container's.
    fn constants(&mut self, items: &mut Vec<Decl>, home: Home) -> Vec<String> {
        for d in items.iter_mut() {
            let members = match d {
                Decl::Class(c) => {
                    let map = self.world.classes.iter().any(|s| s.map && s.name == c.name);
                    // A module's unexported declaration has no JS value
                    // to read a static from (§5).
                    let local = home == Home::Module && c.kind == ClassKind::Interface;
                    match map || local || c.export {
                        true => continue,
                        false => &mut c.members,
                    }
                }
                Decl::Enum(e) => &mut e.members,
                _ => continue,
            };
            if !self.src.chance(64) {
                continue;
            }
            for _ in 0..1 + self.src.count(1) {
                let beside: Vec<&Member> = members.iter().collect();
                let m = self.constant(&beside, &[], true);
                members.insert(self.src.below(members.len() + 1), m);
            }
        }
        let mut names = Vec::new();
        if !self.src.chance(64) {
            return names;
        }
        for _ in 0..1 + self.src.count(2) {
            let (mut beside, mut types) = (Vec::new(), Vec::new());
            for d in items.iter() {
                match d {
                    Decl::Member(m) => beside.push(m),
                    Decl::Class(c) => types.push(c.name.as_str()),
                    Decl::Enum(e) => types.push(e.name.as_str()),
                    Decl::Alias(a) => types.push(a.name.as_str()),
                    Decl::Struct(s) => types.push(s.name.as_str()),
                    Decl::Namespace(_) | Decl::Module(_) => {}
                }
            }
            let m = self.constant(&beside, &types, false);
            names.extend(m.kind.name().map(str::to_string));
            items.insert(self.src.below(items.len() + 1), Decl::Member(m));
        }
        names
    }

    /// A map's properties: getters, `least` of them or up to two more, by
    /// names the text quotes too.
    fn properties(&mut self, least: usize) -> Vec<Member> {
        let mut names: Vec<&str> = Vec::new();
        for _ in 0..least + self.src.count(2) {
            let name = *self.src.pick(&KEYS);
            if !names.contains(&name) {
                names.push(name);
            }
        }
        let property = |name: &str| Member {
            meta: meta(),
            export: false,
            is_static: false,
            kind: MemberKind::Get(name.into()),
            tparams: Vec::new(),
            params: Vec::new(),
            result: self.simple(&[]),
            throws: None,
        };
        names.into_iter().map(property).collect()
    }

    fn map(&mut self, c: usize) -> Class {
        Class {
            members: self.properties(1),
            ..interface(self.world.classes[c].name.clone())
        }
    }

    /// An `instance` test (§4) of `of` and `props`, with a property or an
    /// alternative more, each of any object where `of` is none. What is
    /// added goes by the names given so far, and takes nothing from the
    /// source: the declarations after it are drawn as they were.
    fn instance(&mut self, of: Option<Path>, props: Vec<(String, Literal)>) -> JsEntry {
        let n = self.next;
        let mut props: Vec<(String, Holds)> =
            props.into_iter().map(|(k, l)| (k, Holds::Lit(l))).collect();
        if n.is_multiple_of(3) {
            let code = Holds::Lit(Literal::Int((n % 8) as i64));
            props.push(("code".to_string(), code));
        }
        // One that is there, whatever it holds.
        if n % 7 == 2 {
            props.push(("detail".to_string(), Holds::There));
        }
        // One of a kind: a word's, or a JS global's, which no IR
        // declares.
        if n % 5 == 3 {
            let kind = match (n / 5) % 6 {
                0 => PropKind::Str,
                1 => PropKind::Number,
                2 => PropKind::Bool,
                3 => PropKind::BigInt,
                4 => PropKind::Array,
                _ => PropKind::Class(Path::new(["WeakRef"])),
            };
            props.push(("items".to_string(), Holds::Kind(kind)));
        }
        if of.is_none() && props.is_empty() {
            let name = Holds::Lit(Literal::Str(self.fresh("Err")));
            props.push(("name".to_string(), name));
        }
        let mut preds = vec![InstancePred { of, props }];
        if n % 4 == 1 {
            let kind = Holds::Lit(Literal::Str(self.fresh("Err")));
            let kind = ("kind".to_string(), kind);
            preds.push(InstancePred {
                of: None,
                props: vec![kind],
            });
        }
        JsEntry::Instance(preds)
    }

    /// Whether `t`, an argument an interface is implemented at, stands
    /// wherever its type parameter is written: under an empty, as an
    /// element and a bounded argument, and in an alias's arguments, which
    /// take no alias and no payload enum.
    fn stands(&self, t: &Type, scope: &[String]) -> bool {
        let param = |r: &TypeRef| match r.path.segments.as_slice() {
            [name] => r.path.base == Base::Lexical && scope.contains(name),
            _ => false,
        };
        // Each declaration has a name of its own.
        let declared = |r: &TypeRef| {
            let name = r.path.segments.last();
            let alias = |a: &AliasSig| Some(&a.name) == name;
            let payload = |e: &EnumSig| {
                Some(&e.name) == name && matches!(e.shape, Shape::Payload | Shape::Apart)
            };
            !self.world.aliases.iter().any(alias) && !self.world.enums.iter().any(payload)
        };
        let mut stands = matches!(
            t,
            Type::Any | Type::StrBox | Type::Scalar(_) | Type::Named(_)
        );
        t.walk(&mut |t| {
            stands &= match t {
                Type::Unit => false,
                Type::Named(r) => param(r) || declared(r),
                _ => true,
            }
        });
        stands
    }

    /// The instance members of the interface `p` at `args`, and of what it
    /// extends, for a class of the type parameters `scope` to declare
    /// (§4): each that is a property `has` lacks, with the arguments
    /// written in. An argument that doesn't stand where a member writes
    /// its parameter is `Any`, as the parameter erased.
    fn conform(
        &self,
        p: usize,
        args: &[Type],
        scope: &[String],
        (seen, has): (&mut Vec<usize>, &mut Vec<String>),
        out: &mut Vec<Member>,
    ) {
        if seen.contains(&p) {
            return;
        }
        seen.push(p);
        let (class, parents) = &self.world.filled[p];
        let own: Vec<String> = class.tparams.iter().map(|p| p.name.clone()).collect();
        let args: BTreeMap<String, Type> = own.iter().cloned().zip(args.iter().cloned()).collect();
        // What else a member names, it names past a type parameter of the
        // class (§4).
        let path = |p: &Path| match p.segments.as_slice() {
            [name] if p.base == Base::Lexical && scope.contains(name) => {
                Path::rooted([name.as_str()])
            }
            _ => p.clone(),
        };
        // Overloads are one property. An optional one is left to the
        // class every other time, which takes nothing from the source.
        let had = has.clone();
        let optional = |s: &String| {
            let declares = |m: &&Member| slot(m).as_ref() == Some(s);
            class
                .members
                .iter()
                .filter(declares)
                .any(|m: &Member| keyed::is_optional(m))
        };
        let mut left = Vec::new();
        for m in &class.members {
            let Some(slot) = slot(m).filter(|s| !had.contains(s)) else {
                continue;
            };
            if left.contains(&slot) || (p + has.len()).is_multiple_of(2) && optional(&slot) {
                left.push(slot);
                continue;
            }
            has.push(slot);
            out.push(conformed(m, &args, &path));
        }
        for (parent, r) in parents.iter().zip(&class.extends) {
            let erased = |t: &Type| match self.stands(t, &own) {
                true => placed(t, &args, &path),
                false => Type::Any,
            };
            let args: Vec<Type> = r.args.iter().map(erased).collect();
            self.conform(*parent, &args, scope, (seen, has), out);
        }
    }

    fn class(&mut self, c: usize) -> Class {
        let sig = &self.world.classes[c];
        if sig.map {
            let map = self.map(c);
            self.world.filled.push((map.clone(), Vec::new()));
            return map;
        }
        let (kind, export, home) = (sig.kind, sig.export, sig.home);
        let name = sig.name.clone();
        let tparams = sig.tparams.clone();
        let scope: Vec<String> = tparams.iter().map(|p| p.name.clone()).collect();
        self.shadow = scope.clone();
        self.owner = Some(name.clone());
        let role = match export {
            true => Role::Export,
            false => Role::Import,
        };
        // Parents are imported classes declared before this one, so the
        // hierarchy has no cycle. A class extends one class, an exported
        // one too (§17), and implements the interfaces (§4).
        let (mut extends, mut bases) = (Vec::new(), Vec::new());
        let mut interfaces: Vec<(usize, TypeRef)> = Vec::new();
        for _ in 0..self.src.count(if export { 1 } else { 2 }) {
            if c == 0 {
                break;
            }
            let p = self.src.below(c);
            let parent = &self.world.classes[p];
            if parent.export {
                continue;
            }
            let implemented = kind == ClassKind::Class && parent.kind == ClassKind::Interface;
            let Type::Named(r) = self.class_ref(p, &scope) else {
                continue;
            };
            if implemented {
                if !interfaces.iter().any(|(_, i)| *i == r) {
                    interfaces.push((p, r));
                }
            } else if !extends.contains(&r) && (kind == ClassKind::Interface || extends.is_empty())
            {
                extends.push(r);
                bases.push(p);
            }
        }
        // A module's unexported declaration has no JS value to construct
        // or to read a static from (§5).
        let value = !(home == Home::Module && kind == ClassKind::Interface);
        let mut members = Vec::new();
        for _ in 0..self.src.count(4) {
            let n = self.fresh("m");
            let mut m = match self.src.below(8) {
                0..=3 => self.member(MemberKind::Method(n), role, &scope),
                4 => self.member(MemberKind::Get(n), role, &scope),
                5 => self.member(MemberKind::Set(n), role, &scope),
                6 if kind == ClassKind::Class => self.member(MemberKind::New(None), role, &scope),
                _ if kind == ClassKind::Class => {
                    self.member(MemberKind::New(Some(n)), role, &scope)
                }
                // A dictionary interface is made as `{}` (§6).
                _ => Member {
                    meta: js(vec![JsEntry::Object(Expr::object(Vec::new()))]),
                    export: false,
                    is_static: false,
                    kind: MemberKind::New(None),
                    tparams: Vec::new(),
                    params: Vec::new(),
                    result: Type::Unit,
                    throws: None,
                },
            };
            let constructor = matches!(m.kind, MemberKind::New(_));
            if !constructor && m.meta.attrs.js.rename().is_none() && self.src.chance(16) {
                let symbol = *self.src.pick(WELL_KNOWN_SYMBOLS);
                m.meta.attrs.js.push(JsEntry::Symbol(symbol.into()));
            }
            if !value && constructor && m.meta.attrs.js.object().is_none() {
                continue;
            }
            m.is_static = value && !constructor && self.src.chance(48);
            // Every other member has a name of its own, and so a key of
            // its own.
            let unnamed = |m: &Member| m.kind == MemberKind::New(None);
            if unnamed(&m) && members.iter().any(unnamed) {
                continue;
            }
            let mut other = self.overload(&mut m);
            if role == Role::Import && other.is_none() {
                other = self.element(&mut m);
            }
            // An import's method is one its object needn't have, at
            // times (§6), by the names given so far.
            let method = matches!(m.kind, MemberKind::Method(_)) && !m.is_static;
            if role == Role::Import && method && m.indexing().is_none() && self.next % 7 == 3 {
                m.meta.attrs.js.push(JsEntry::Optional);
            }
            if let (MemberKind::Get(name), false) = (&m.kind, m.is_static) {
                self.world.getters.push((c, name.clone()));
            }
            members.push(m);
            members.extend(other);
        }
        self.shadow.clear();
        self.owner = None;
        // A class has the properties of the classes above it, and declares
        // those of what it implements. This takes nothing from the source.
        let mut has: Vec<String> = members.iter().filter_map(slot).collect();
        let mut above = bases.first().filter(|_| kind == ClassKind::Class);
        while let Some(&p) = above {
            let (parent, higher) = &self.world.filled[p];
            has.extend(parent.members.iter().filter_map(slot));
            above = higher.first();
        }
        let (mut seen, mut implements) = (Vec::new(), Vec::new());
        for (p, r) in interfaces {
            let erased = |t: &Type| match self.stands(t, &scope) {
                true => t.clone(),
                false => Type::Any,
            };
            let args: Vec<Type> = r.args.iter().map(erased).collect();
            let (mut visited, mut had, mut declared) = (seen.clone(), has.clone(), Vec::new());
            self.conform(p, &args, &scope, (&mut visited, &mut had), &mut declared);
            // An exported class's members are exports, which the
            // language provides each of.
            if export && !declared.iter().all(incoming) {
                continue;
            }
            if export {
                let optional = |e: &JsEntry| *e != JsEntry::Optional;
                (declared.iter_mut()).for_each(|m| m.meta.attrs.js.retain(optional));
            }
            (seen, has) = (visited, had);
            members.extend(declared);
            implements.push(r);
        }
        // An imported class or interface may state its own test (§4).
        let meta = match !export && self.next.is_multiple_of(5) {
            true => {
                let global = ERROR_CLASSES[self.next as usize % ERROR_CLASSES.len()];
                let of = (self.next.is_multiple_of(2)).then(|| Path::new([global]));
                js(vec![self.instance(of, Vec::new())])
            }
            false => meta(),
        };
        let class = Class {
            meta,
            kind,
            type_level: false,
            export,
            name,
            tparams,
            extends,
            implements,
            assoc: Vec::new(),
            members,
        };
        self.world.filled.push((class.clone(), bases));
        class
    }

    fn enumeration(&mut self, e: usize) -> Enum {
        let sig = &self.world.enums[e];
        let (shape, name, extended) = (sig.shape, sig.name.clone(), sig.base);
        let base = sig.base.map(|b| {
            let b = &self.world.enums[b];
            self.path(b.home, &b.name)
        });
        let mut arms = Vec::new();
        // A number's arm is named by the number, as the producer names it.
        let unit = |g: &mut Self, literal: Literal| {
            let fresh = g.fresh("Arm");
            Arm {
                name: match &literal {
                    Literal::Int(_) | Literal::Float(_) => {
                        ts_gen_abi::text::print_literal(&literal)
                    }
                    _ => fresh,
                },
                meta: js(vec![JsEntry::Literal(literal)]),
                payload: Vec::new(),
                value: None,
            }
        };
        match shape {
            Shape::Literal => {
                // A literal of any kind, each one once in the enum and its
                // bases: a boolean first, in an enum with no base. The
                // kind is the counter's, which reads nothing of the source.
                for at in 0..1 + self.src.count(3) {
                    let literal = match (self.next % 4, at) {
                        (0, 0) if extended.is_none() => Literal::Bool(self.next.is_multiple_of(8)),
                        (1, _) => Literal::Int(self.next as i64 - 8),
                        (2, 1) => Literal::Float(Float(self.next as f64 + 0.5)),
                        _ => Literal::Str(self.fresh("lit")),
                    };
                    arms.push(unit(self, literal));
                }
                if self.src.chance(48) {
                    let target = self.src.pick(&arms).name.clone();
                    arms.push(Arm {
                        meta: meta(),
                        name: self.fresh("Arm"),
                        payload: Vec::new(),
                        value: Some(ArmValue::Alias(target)),
                    });
                }
            }
            Shape::Carrier(carrier) => {
                let (min, max) = range(carrier);
                let mut values: Vec<i64> = Vec::new();
                for _ in 0..1 + self.src.count(3) {
                    let v = match self.src.below(4) {
                        0 => min,
                        1 => max,
                        _ => (self.src.byte() as i64).clamp(min, max),
                    };
                    if values.contains(&v) {
                        continue;
                    }
                    values.push(v);
                    arms.push(Arm {
                        meta: meta(),
                        name: self.fresh("Arm"),
                        payload: Vec::new(),
                        value: Some(ArmValue::Int(v)),
                    });
                }
            }
            Shape::Payload => {
                self.enums_before = Some(e);
                for _ in 0..1 + self.src.count(3) {
                    let payload = (0..1 + self.src.count(1))
                        .map(|_| match self.src.below(16) {
                            14 => Type::Unit,
                            _ => self.nested(Slot::Elem, &[], 2),
                        })
                        .collect();
                    arms.push(Arm {
                        meta: meta(),
                        name: self.fresh("Arm"),
                        payload,
                        value: None,
                    });
                }
                self.enums_before = None;
                // An arm of a recursive alias.
                let aliases = 0..self.world.aliases.len();
                let recursive: Vec<usize> = aliases
                    .filter(|&a| self.world.aliases[a].body == Body::Rec)
                    .collect();
                if !recursive.is_empty() && self.src.chance(48) {
                    let a = *self.src.pick(&recursive);
                    self.world.holders.push((a, e));
                    let sig = &self.world.aliases[a];
                    let payload = vec![named(self.path(sig.home, &sig.name), Vec::new())];
                    arms.push(Arm {
                        meta: meta(),
                        name: self.fresh("Arm"),
                        payload,
                        value: None,
                    });
                }
            }
            Shape::Apart => {
                let scalar = *self.src.pick(&[Scalar::F64, Scalar::U32, Scalar::I8]);
                let vec = *self.src.pick(&VEC_ELEMS);
                let mut payloads = vec![
                    Type::Str,
                    Type::Scalar(scalar),
                    Type::Scalar(Scalar::Bool),
                    Type::Vec(Box::new(Type::Scalar(vec))),
                    Type::Array(Box::new(Type::Str)),
                ];
                for i in (1..payloads.len()).rev() {
                    payloads.swap(i, self.src.below(i + 1));
                }
                payloads.truncate(1 + self.src.count(payloads.len() - 1));
                for payload in payloads {
                    // An arm's own test, in place of its payload's (§8).
                    let meta = match self.next.is_multiple_of(6) {
                        true => js(vec![self.instance(None, Vec::new())]),
                        false => meta(),
                    };
                    arms.push(Arm {
                        meta,
                        name: self.fresh("Arm"),
                        payload: vec![payload],
                        value: None,
                    });
                }
                if self.src.chance(64) {
                    let literal = Literal::Str(self.fresh("lit"));
                    arms.push(unit(self, literal));
                }
            }
            Shape::Error => {
                for _ in 0..self.src.count(2) + usize::from(base.is_none()) {
                    let of = Some(Path::new([*self.src.pick(ERROR_CLASSES)]));
                    let props = match self.src.chance(96) {
                        true => vec![("name".to_string(), Literal::Str(self.fresh("Err")))],
                        false => Vec::new(),
                    };
                    let mut entries = vec![self.instance(of, props)];
                    // What it constructs, apart from what it tests (§15).
                    if self.next.is_multiple_of(4) {
                        let class = ERROR_CLASSES[self.next as usize % ERROR_CLASSES.len()];
                        entries.push(JsEntry::New(Path::new([class])));
                    }
                    if self.next % 5 < 2 {
                        entries.push(JsEntry::Args(vec![
                            Expr::name(PAYLOAD),
                            Expr::Lit(Literal::Str(self.fresh("Err"))),
                            Expr::Undefined,
                        ]));
                    }
                    arms.push(Arm {
                        meta: js(entries),
                        name: self.fresh("Arm"),
                        payload: vec![Type::StrBox],
                        value: None,
                    });
                }
            }
        }
        // An enum with no base brings its own `@fallback`: an error enum
        // needs one, and the others may have one.
        let fallback = match shape {
            _ if base.is_some() => false,
            Shape::Error => true,
            Shape::Carrier(_) => false,
            _ => self.src.chance(64),
        };
        if fallback {
            let payload = match shape {
                Shape::Error => vec![Type::StrBox],
                Shape::Apart | Shape::Payload => vec![Type::Any],
                _ => Vec::new(),
            };
            arms.push(Arm {
                meta: Meta {
                    attrs: Attrs {
                        fallback: true,
                        ..Attrs::default()
                    },
                    ..Meta::default()
                },
                name: self.fresh("Arm"),
                payload,
                value: None,
            });
        }
        let payloads = arms.iter().filter(|a| !a.payload.is_empty());
        let mut taken: Vec<Type> = payloads
            .map(|a| match a.payload.as_slice() {
                [t] => t.clone(),
                ts => Type::Tuple(ts.to_vec()),
            })
            .collect();
        taken.extend(extended.iter().flat_map(|b| self.world.taken[*b].clone()));
        self.world.taken.push(taken);
        Enum {
            meta: meta(),
            name,
            carrier: match (shape, &base) {
                (Shape::Carrier(c), None) => Some(c),
                _ => None,
            },
            extends: base.into_iter().collect(),
            arms,
            members: (0..self.src.count(1))
                .map(|_| {
                    let n = self.fresh("m");
                    let mut m = self.member(MemberKind::Method(n), Role::Import, &[]);
                    m.is_static = true;
                    m
                })
                .collect(),
        }
    }

    /// Pass 2: the declarations' bodies and the members around them.
    fn fill(&mut self) -> Ir {
        let mut out = Containers::default();
        for e in 0..self.world.enums.len() {
            let d = self.enumeration(e);
            // Its arms are one per kind of test, which a base's arms could
            // repeat.
            let sig = &self.world.enums[e];
            if sig.shape == Shape::Apart && sig.base.is_none() {
                self.world.apart.push(e);
            }
            out.put(self.world.enums[e].home, Decl::Enum(d));
        }
        for a in 0..self.world.aliases.len() {
            let sig = &self.world.aliases[a];
            let (name, home, n) = (sig.name.clone(), sig.home, sig.tparams);
            let recursive = sig.body == Body::Rec;
            let tparams: Vec<TypeParam> = ["T"][..n]
                .iter()
                .map(|n| TypeParam {
                    name: n.to_string(),
                    bound: None,
                    default: None,
                })
                .collect();
            let scope: Vec<String> = tparams.iter().map(|p| p.name.clone()).collect();
            (self.no_alias, self.at.alias_body) = (true, true);
            let ty = self.alias_body(a, &scope);
            (self.no_alias, self.at.alias_body) = (false, false);
            let alias = Alias {
                meta: meta(),
                name,
                tparams,
                ty,
            };
            if !recursive {
                self.world.written.insert(alias.name.clone(), alias.clone());
            }
            out.put(home, Decl::Alias(alias));
        }
        for c in 0..self.world.classes.len() {
            let d = self.class(c);
            out.put(self.world.classes[c].home, Decl::Class(d));
        }
        // Free functions and global values, imported.
        for _ in 0..self.src.count(4) {
            let home = self.home();
            let n = self.fresh("f");
            let kind = match self.src.below(6) {
                0 => MemberKind::Get(n),
                1 => MemberKind::Set(n),
                _ => MemberKind::Method(n),
            };
            let mut m = self.member(kind, Role::Import, &[]);
            let other = self.overload(&mut m);
            out.put(home, Decl::Member(m));
            if let Some(other) = other {
                out.put(home, Decl::Member(other));
            }
        }
        // The language's exports: functions, and a namespace of them.
        for _ in 0..self.src.count(3) {
            let n = self.fresh("x");
            let mut m = self.member(MemberKind::Method(n), Role::Export, &[]);
            m.export = true;
            let other = self.overload(&mut m);
            out.top.push(Decl::Member(m));
            out.top.extend(other.map(Decl::Member));
        }
        let mut exported = Vec::new();
        for _ in 0..self.src.count(2) {
            let n = self.fresh("x");
            let kind = match self.src.below(4) {
                0 => MemberKind::Get(n),
                _ => MemberKind::Method(n),
            };
            let mut m = self.member(kind, Role::Export, &[]);
            let other = self.overload(&mut m);
            exported.push(Decl::Member(m));
            exported.extend(other.map(Decl::Member));
        }
        self.constants(&mut out.top, Home::Top);
        self.constants(&mut out.namespace, Home::Namespace);
        // The module exports each of its own, which has a JS value (§5).
        for name in self.constants(&mut out.module, Home::Module) {
            if !out.exports.contains(&name) {
                out.exports.push(name);
            }
        }
        let mut items = out.top;
        if !out.namespace.is_empty() {
            items.push(Decl::Namespace(Namespace {
                meta: meta(),
                export: false,
                name: NAMESPACE.into(),
                items: out.namespace,
            }));
        }
        if !out.module.is_empty() {
            items.push(Decl::Module(Module {
                meta: meta(),
                spec: self.world.module.into(),
                items: out.module,
                exports: (!out.exports.is_empty()).then(|| {
                    let names = out.exports.into_iter();
                    names.map(|name| ExportName { name, alias: None }).collect()
                }),
            }));
        }
        if !exported.is_empty() {
            items.push(Decl::Namespace(Namespace {
                meta: meta(),
                export: true,
                name: "default".into(),
                items: exported,
            }));
        }
        Ir {
            lib: None,
            with: Vec::new(),
            items,
        }
    }

    /// Pass 5: the `type interface`s (§4), each a map of getters, or of an
    /// `@js(index)` reader, that extends those before it and the maps a
    /// value is, and what names one where no value of it crosses: a
    /// function keyed by its properties, and a class or an interface that
    /// reads its type parameter as a map alone, bounded by one and given
    /// it or one that extends it, as a parent's argument and a
    /// signature's. Its properties are of what the IR's source declared,
    /// so none is a `type interface`, or of one of `structs` at times: a
    /// property is a value, which a lookup reads. They are after what
    /// that source wrote, and state a feature and a deprecation as it
    /// does.
    fn type_level(&mut self, ir: &mut Ir, structs: &[Type]) {
        if !self.src.chance(96) {
            return;
        }
        let mut out: Vec<(Home, Decl)> = Vec::new();
        // Each with the `type interface`s it extends.
        let mut maps: Vec<(Home, String, Vec<usize>)> = Vec::new();
        let valued: Vec<(Home, String)> = (self.world.maps.iter())
            .map(|c| &self.world.classes[*c])
            .map(|sig| (sig.home, sig.name.clone()))
            .collect();
        for _ in 0..1 + self.src.count(2) {
            let (home, name) = (self.home(), self.fresh("M"));
            let (mut extends, mut above) = (Vec::new(), Vec::new());
            for _ in 0..self.src.count(2) {
                let p = self.src.below(maps.len() + valued.len());
                let parent = match (maps.get(p), valued.get(p.saturating_sub(maps.len()))) {
                    (Some((home, name, _)), _) => {
                        above.push(p);
                        self.path(*home, name)
                    }
                    (None, Some((home, name))) => self.path(*home, name),
                    (None, None) => break,
                };
                let parent = TypeRef {
                    path: parent,
                    args: Vec::new(),
                };
                if !extends.contains(&parent) {
                    extends.push(parent);
                }
            }
            // An open map: every string is a key of it (§13).
            let mut members = Vec::new();
            if self.src.chance(48) {
                let value = self.simple(&[]);
                members.push(Member {
                    meta: js(vec![JsEntry::Index]),
                    export: false,
                    is_static: false,
                    kind: MemberKind::Method(self.fresh("m")),
                    tparams: Vec::new(),
                    params: vec![param("key", Type::Str)],
                    result: match self.src.flip() {
                        false => value,
                        true => Type::Nullable(Box::new(value), false),
                    },
                    throws: None,
                });
            }
            let least = usize::from(members.is_empty() && extends.is_empty());
            members.extend(self.properties(least));
            if !structs.is_empty() && self.src.chance(64) {
                let read = self.src.below(3);
                if let Some(m) = members.last_mut() {
                    let of = self.src.pick(structs).clone();
                    m.result = match read {
                        0 => of,
                        1 => Type::Nullable(Box::new(of), false),
                        _ => Type::Array(Box::new(of)),
                    };
                }
            }
            let map = Class {
                type_level: true,
                extends,
                members,
                ..interface(name.clone())
            };
            out.push((home, Decl::Class(map)));
            for _ in 0..self.src.count(2) {
                let map = named(self.path(home, &name), Vec::new());
                let f = MemberKind::Method(self.fresh("f"));
                out.push((self.home(), Decl::Member(self.keyed_by(map, f))));
            }
            maps.push((home, name, above));
        }
        if self.src.flip() {
            self.listener(&maps, &mut out);
        }
        for (home, mut d) in out {
            annotate(self.src, std::slice::from_mut(&mut d));
            put(&mut ir.items, home, self.world.module, d);
        }
    }

    /// A class or an interface that reads its type parameter as a map
    /// alone (§4), bounded by one of `maps`, and what names it at one that
    /// is the bound or extends it: a class or an interface that extends
    /// it, and a function that takes or returns it.
    fn listener(&mut self, maps: &[(Home, String, Vec<usize>)], out: &mut Vec<(Home, Decl)>) {
        let bound = self.src.below(maps.len());
        let map = |g: &Self, m: usize| named(g.path(maps[m].0, &maps[m].1), Vec::new());
        let (home, name) = (self.home(), self.fresh("C"));
        let kind = match self.src.flip() {
            false => ClassKind::Class,
            true => ClassKind::Interface,
        };
        let read = Type::named(["M"]);
        let members = (0..1 + self.src.count(1))
            .map(|_| {
                let m = MemberKind::Method(self.fresh("m"));
                self.keyed_by(read.clone(), m)
            })
            .collect();
        let listener = Class {
            kind,
            tparams: vec![TypeParam {
                name: "M".into(),
                bound: Some(Bound::Subtype(map(self, bound))),
                default: self.src.flip().then(|| map(self, bound)),
            }],
            members,
            ..interface(name.clone())
        };
        out.push((home, Decl::Class(listener)));
        // The maps a value of the bound's type would be.
        let mut within = vec![bound];
        for (m, (.., above)) in maps.iter().enumerate().skip(bound + 1) {
            if above.iter().any(|above| within.contains(above)) {
                within.push(m);
            }
        }
        for _ in 0..1 + self.src.count(1) {
            let arg = *self.src.pick(&within);
            let at = TypeRef {
                path: self.path(home, &name),
                args: vec![map(self, arg)],
            };
            let home = self.home();
            let d = match self.src.below(3) {
                0 => Decl::Class(Class {
                    // A class extends a class, and an interface either.
                    kind: match kind {
                        ClassKind::Class if self.src.flip() => ClassKind::Class,
                        _ => ClassKind::Interface,
                    },
                    extends: vec![at],
                    ..interface(self.fresh("C"))
                }),
                way => {
                    let (params, result) = match way {
                        1 => (vec![param("on", Type::Named(at))], Type::Unit),
                        _ => (Vec::new(), Type::Named(at)),
                    };
                    Decl::Member(Member {
                        meta: meta(),
                        export: false,
                        is_static: false,
                        kind: MemberKind::Method(self.fresh("f")),
                        tparams: Vec::new(),
                        params,
                        result,
                        throws: None,
                    })
                }
            };
            out.push((home, d));
        }
    }

    /// An alias's type goes wherever its reference does, so it's one every
    /// position takes, and it names no other alias.
    fn alias_body(&mut self, a: usize, scope: &[String]) -> Type {
        let sig = &self.world.aliases[a];
        let (body, empty) = (sig.body, sig.empty);
        let ty = match body {
            Body::Value => self.value_body(a, scope),
            Body::Fn => {
                let params = (0..self.src.count(2)).map(|_| self.simple(scope));
                let params = params.collect();
                let result = match self.src.below(3) {
                    0 => Type::Unit,
                    _ => self.simple(scope),
                };
                Type::Fn(Box::new(FnType {
                    params,
                    rest: false,
                    result,
                    throws: self.throws(),
                }))
            }
            Body::Future => {
                let value = match self.src.below(4) {
                    0 => Type::Unit,
                    _ => self.simple(scope),
                };
                Type::Future(Box::new(value), self.rejects())
            }
            Body::Rec => self.rec_body(a),
        };
        let under = |t, null| Type::Nullable(Box::new(t), null);
        match empty {
            (false, false) => ty,
            (true, false) => under(ty, false),
            (false, true) => under(ty, true),
            (true, true) => under(under(ty, false), true),
        }
    }

    fn value_body(&mut self, a: usize, scope: &[String]) -> Type {
        let classes = self.world.classes.len();
        match self.src.below(6) {
            0 => Type::Str,
            1 => Type::Scalar(*self.src.pick(&Scalar::ALL)),
            2 => Type::Array(Box::new(Type::Str)),
            3 if classes > 0 => {
                let c = self.src.below(classes);
                if scope.is_empty() && self.world.aliases[a].empty != (false, false) {
                    self.world.optional.push((a, c));
                }
                self.class_ref(c, scope)
            }
            4 if !scope.is_empty() => Type::ArrBox(Box::new(Type::named([scope[0].as_str()]))),
            _ => Type::Tuple(vec![Type::Scalar(Scalar::U32), Type::Str]),
        }
    }

    /// A function type that reaches its own alias (§3): by a parameter or
    /// its result, as it is or inside another type.
    fn rec_body(&mut self, a: usize) -> Type {
        let sig = &self.world.aliases[a];
        let me = named(self.path(sig.home, &sig.name), Vec::new());
        // An enum whose arm holds the alias reaches it too.
        let holders = self.world.holders.iter();
        let holders = holders.filter(|(alias, _)| *alias == a).map(|(_, e)| *e);
        let holders = gaps::taken_by_alias(holders.collect());
        let edge = match self.src.below(5 + holders.len()) {
            0 => me,
            1 => Type::Array(Box::new(Type::Nullable(Box::new(me), true))),
            2 => Type::Nullable(Box::new(me), false),
            3 => Type::Tuple(vec![me, Type::Scalar(Scalar::U8)]),
            4 => Type::Future(Box::new(me), Path::err()),
            n => {
                let e = &self.world.enums[holders[n - 5]];
                named(self.path(e.home, &e.name), Vec::new())
            }
        };
        let (params, result) = match self.src.below(3) {
            0 => (vec![edge], Type::Unit),
            1 => (vec![Type::Str, edge.clone()], edge),
            _ => (Vec::new(), edge),
        };
        let throws = self.throws();
        Type::Fn(Box::new(FnType {
            params,
            rest: false,
            result,
            throws,
        }))
    }
}

/// A struct's property names (§4): an identifier, what the text quotes,
/// the empty name, an index, which JS enumerates first, the name an
/// object literal gives its prototype by, and a property of
/// `Object.prototype`.
const FIELDS: [&str; 13] = [
    "x",
    "y",
    "label",
    "content-type",
    "a b",
    "say \"hi\"",
    "",
    "0",
    "10",
    "__proto__",
    "constructor",
    "struct",
    "été",
];

/// A struct declared (§4).
struct Record {
    name: String,
    home: Home,
    /// Whether every position takes it: it holds no `unit`, and names no
    /// alias and no enum with a payload, at any depth.
    plain: bool,
}

/// What a declaration is laid out with (§4): an alias's type, an enum's
/// payloads and bases, a struct's fields.
struct Laid {
    scope: Vec<String>,
    types: Vec<Type>,
    alias: bool,
}

fn laid(items: &[Decl], out: &mut BTreeMap<String, Laid>) {
    for d in items {
        let (name, scope, types, alias) = match d {
            Decl::Namespace(n) => {
                laid(&n.items, out);
                continue;
            }
            Decl::Module(m) => {
                laid(&m.items, out);
                continue;
            }
            Decl::Alias(a) => {
                let scope = a.tparams.iter().map(|p| p.name.clone()).collect();
                (&a.name, scope, vec![a.ty.clone()], true)
            }
            Decl::Enum(e) => {
                let payloads = e.arms.iter().flat_map(|a| a.payload.iter().cloned());
                let bases = e.extends.iter().map(|b| named(b.clone(), Vec::new()));
                (&e.name, Vec::new(), payloads.chain(bases).collect(), false)
            }
            Decl::Struct(s) => {
                let fields = s.fields.iter().map(|f| f.ty.clone()).collect();
                (&s.name, Vec::new(), fields, false)
            }
            Decl::Class(_) | Decl::Member(_) => continue,
        };
        let laid = Laid {
            scope,
            types,
            alias,
        };
        out.insert(name.clone(), laid);
    }
}

/// Whether `r` names a type parameter of `scope` (§4).
fn names_param(r: &TypeRef, scope: &[String]) -> bool {
    match r.path.segments.as_slice() {
        [name] => r.path.base == Base::Lexical && scope.contains(name),
        _ => false,
    }
}

/// Whether the layout of `t`, written under `scope`, comes to the
/// declaration `to` (§4): through an element, a tuple, a box of either, a
/// future, a function type, an alias, an enum's payloads or a struct's
/// fields, and not through an argument of a class, which is laid out
/// nowhere. Each declaration has a name of its own.
fn reaches(
    index: &BTreeMap<String, Laid>,
    t: &Type,
    scope: &[String],
    to: &str,
    seen: &mut Vec<String>,
) -> bool {
    let any =
        |ts: &[Type], seen: &mut Vec<String>| ts.iter().any(|t| reaches(index, t, scope, to, seen));
    match t {
        Type::Nullable(t, _) | Type::Array(t) | Type::ArrBox(t) => {
            reaches(index, t, scope, to, seen)
        }
        Type::Tuple(ts) | Type::TupleBox(ts) => any(ts, seen),
        Type::Future(value, error) => {
            reaches(index, value, scope, to, seen) || reaches_through(index, error, to, seen)
        }
        Type::Fn(f) => {
            let thrown = f.throws.as_ref();
            any(&f.params, seen)
                || reaches(index, &f.result, scope, to, seen)
                || thrown.is_some_and(|e| reaches_through(index, e, to, seen))
        }
        Type::Named(r) if names_param(r, scope) => false,
        Type::Named(r) => {
            // An alias's arguments are laid out where its type writes them.
            let name = r.path.segments.last();
            let alias = name.and_then(|n| index.get(n)).is_some_and(|l| l.alias);
            reaches_through(index, &r.path, to, seen) || alias && any(&r.args, seen)
        }
        Type::Index(..) => true,
        _ => false,
    }
}

/// [`reaches`], of what the declaration `path` names is laid out with.
fn reaches_through(
    index: &BTreeMap<String, Laid>,
    path: &Path,
    to: &str,
    seen: &mut Vec<String>,
) -> bool {
    let Some(name) = path.segments.last() else {
        return false;
    };
    if name == to {
        return true;
    }
    let Some(laid) = index.get(name).filter(|_| !seen.contains(name)) else {
        return false;
    };
    seen.push(name.clone());
    let mut inner = |t: &Type| reaches(index, t, &laid.scope, to, seen);
    laid.types.iter().any(&mut inner)
}

/// A type a value has, with the type parameters in scope where it's
/// written and the declaration it's laid out with: an alias, an enum or
/// a struct.
type Site<'f> = &'f mut dyn FnMut(&mut Type, &[String], Option<&str>);

/// Each parameter, result, payload, alias type and field of `items`. A
/// bound, a default and a parent's arguments are repeated where their
/// class is named, so they stand as they are.
fn sites(items: &mut [Decl], f: Site<'_>) {
    fn member(m: &mut Member, scope: &[String], f: Site<'_>) {
        if matches!(m.kind, MemberKind::Const(..)) {
            return;
        }
        let own = m.tparams.iter().map(|p| p.name.clone());
        let scope: Vec<String> = scope.iter().cloned().chain(own).collect();
        for p in &mut m.params {
            f(&mut p.ty, &scope, None);
        }
        f(&mut m.result, &scope, None);
    }
    for d in items {
        match d {
            Decl::Namespace(n) => sites(&mut n.items, f),
            Decl::Module(m) => sites(&mut m.items, f),
            Decl::Class(c) => {
                let scope: Vec<String> = c.tparams.iter().map(|p| p.name.clone()).collect();
                for m in &mut c.members {
                    member(m, &scope, f);
                }
            }
            Decl::Enum(e) => {
                let payloads = e.arms.iter_mut().flat_map(|a| &mut a.payload);
                payloads.for_each(|t| f(t, &[], Some(&e.name)));
                e.members.iter_mut().for_each(|m| member(m, &[], f));
            }
            Decl::Alias(a) => {
                let scope: Vec<String> = a.tparams.iter().map(|p| p.name.clone()).collect();
                f(&mut a.ty, &scope, Some(&a.name));
            }
            Decl::Struct(s) => {
                let fields = s.fields.iter_mut();
                fields.for_each(|field| f(&mut field.ty, &[], Some(&s.name)));
            }
            Decl::Member(m) => member(m, &[], f),
        }
    }
}

/// Each tuple of `t`, outermost first, and of what `f` leaves of it. A
/// type argument is looked into where `open` takes it.
fn tuples(t: &mut Type, open: &dyn Fn(&TypeRef, usize) -> bool, f: &mut dyn FnMut(&mut Type)) {
    if matches!(t, Type::Tuple(_)) {
        f(t);
    }
    match t {
        Type::Nullable(t, _) | Type::Array(t) | Type::ArrBox(t) | Type::Future(t, _) => {
            tuples(t, open, f)
        }
        Type::Tuple(ts) | Type::TupleBox(ts) => ts.iter_mut().for_each(|t| tuples(t, open, f)),
        Type::Fn(fun) => {
            fun.params.iter_mut().for_each(|t| tuples(t, open, f));
            tuples(&mut fun.result, open, f);
        }
        Type::Named(r) => {
            let opens: Vec<bool> = (0..r.args.len()).map(|i| open(r, i)).collect();
            for (arg, _) in r.args.iter_mut().zip(opens).filter(|(_, open)| *open) {
                tuples(arg, open, f);
            }
        }
        _ => {}
    }
}

/// `t` written inside a declaration of `tparams`: a path one of them
/// would take is from the root, past the parameter (§4).
fn past(t: &Type, tparams: &[TypeParam]) -> Type {
    t.map(&|t| {
        let Type::Named(r) = t else {
            return None;
        };
        let first = r.path.segments.first();
        let taken = r.path.base == Base::Lexical && tparams.iter().any(|p| Some(&p.name) == first);
        let path = match taken {
            true => Path::rooted(r.path.segments.clone()),
            false => r.path.clone(),
        };
        let args = r.args.iter().map(|a| past(a, tparams)).collect();
        Some(Type::Named(TypeRef { path, args }))
    })
}

fn class_named<'i>(items: &'i mut [Decl], name: &str) -> Option<&'i mut Class> {
    for d in items {
        let found = match d {
            Decl::Class(c) if c.name == name => Some(c),
            Decl::Namespace(n) => class_named(&mut n.items, name),
            Decl::Module(m) => class_named(&mut m.items, name),
            _ => None,
        };
        if found.is_some() {
            return found;
        }
    }
    None
}

fn enum_named<'i>(items: &'i mut [Decl], name: &str) -> Option<&'i mut Enum> {
    for d in items {
        let found = match d {
            Decl::Enum(e) if e.name == name => Some(e),
            Decl::Namespace(n) => enum_named(&mut n.items, name),
            Decl::Module(m) => enum_named(&mut m.items, name),
            _ => None,
        };
        if found.is_some() {
            return found;
        }
    }
    None
}

/// Pass 4: the structs (§4). A struct is the tuple of its fields
/// wherever it's named, so a tuple the passes before wrote is made one
/// of its elements where it stands, with fields more at times: in a
/// parameter and a result, an export's too, an element, a tuple, a
/// future, a function type, a type argument, a payload, an alias's type
/// and another struct's field. A tuple that names a type parameter stays
/// one, as a struct has none, and so does one whose struct would reach
/// what it's laid out with. Those any position takes are then named by
/// members of their own.
struct Structs<'s, 'a, 'w> {
    src: &'s mut Source<'a>,
    world: &'w World,
    made: Vec<Record>,
    /// How many members name one.
    members: usize,
}

impl<'s, 'a, 'w> Structs<'s, 'a, 'w> {
    fn new(src: &'s mut Source<'a>, world: &'w World) -> Self {
        Structs {
            src,
            world,
            made: Vec::new(),
            members: 0,
        }
    }

    fn path(&self, home: Home, name: &str) -> Path {
        match home {
            Home::Top => Path::new([name]),
            Home::Namespace => Path::new([NAMESPACE, name]),
            Home::Module => Path::in_module(self.world.module, [name]),
        }
    }

    fn reference(&self, s: usize) -> Type {
        let s = &self.made[s];
        named(self.path(s.home, &s.name), Vec::new())
    }

    /// The structs any position takes.
    fn plain(&self) -> Vec<usize> {
        (0..self.made.len())
            .filter(|&s| self.made[s].plain)
            .collect()
    }

    /// One of [`Structs::plain`], which there is.
    fn one(&mut self) -> Type {
        let s = *self.src.pick(&self.plain());
        self.reference(s)
    }

    /// A class whose every type parameter takes any argument, at `arg`
    /// and strings.
    fn class_of(&mut self, arg: &Type) -> Option<Type> {
        let free = |c: &&ClassSig| {
            !c.map && !c.tparams.is_empty() && c.tparams.iter().all(|p| p.bound.is_none())
        };
        let classes: Vec<&ClassSig> = self.world.classes.iter().filter(free).collect();
        if classes.is_empty() {
            return None;
        }
        let c = *self.src.pick(&classes);
        let mut args = vec![Type::Str; c.tparams.len()];
        args[0] = arg.clone();
        Some(named(self.path(c.home, &c.name), args))
    }

    /// Gives the structs any position takes.
    fn declare(mut self, ir: &mut Ir) -> Vec<Type> {
        self.declare_in(ir);
        let plain = self.plain();
        plain.into_iter().map(|s| self.reference(s)).collect()
    }

    fn declare_in(&mut self, ir: &mut Ir) {
        if !self.src.chance(208) {
            return;
        }
        for _ in 0..1 + self.src.count(3) {
            if !self.of_a_tuple(ir) {
                break;
            }
        }
        if self.made.is_empty() || self.src.chance(64) {
            let fields = (0..1 + self.src.count(2)).map(|_| self.field()).collect();
            self.put(ir, fields);
        }
        if self.plain().is_empty() {
            return;
        }
        for _ in 0..self.src.count(2) {
            let m = self.member(false);
            ir.items.push(Decl::Member(m));
        }
        if self.src.chance(96) {
            let m = self.member(true);
            ir.items.push(Decl::Member(m));
        }
        // A class's own member, an exported class's too. A class
        // implementing an interface declares the interface's, and those
        // of what it extends, so it's one nothing extends.
        let above = |c: usize| {
            self.world
                .filled
                .iter()
                .any(|(_, bases)| bases.contains(&c))
        };
        let classes: Vec<&ClassSig> = (self.world.classes.iter().enumerate())
            .filter(|(i, c)| c.kind == ClassKind::Class && !above(*i))
            .map(|(_, c)| c)
            .collect();
        if !classes.is_empty() && self.src.chance(96) {
            let c = *self.src.pick(&classes);
            let mut m = self.member(false);
            for t in m
                .params
                .iter_mut()
                .map(|p| &mut p.ty)
                .chain([&mut m.result])
            {
                *t = past(t, &c.tparams);
            }
            if let Some(class) = class_named(&mut ir.items, &c.name) {
                class.members.push(m);
            }
        }
        // An arm of one, tested as any object (§8): after the arms that
        // test for an object of a kind, and ahead of the `@fallback`.
        if !self.world.apart.is_empty() && self.src.chance(96) {
            let e = &self.world.enums[*self.src.pick(&self.world.apart)];
            let payload = vec![self.one()];
            if let Some(e) = enum_named(&mut ir.items, &e.name) {
                let fallback = e.arms.iter().position(|a| a.meta.attrs.fallback);
                let arm = Arm {
                    meta: meta(),
                    name: "Record".into(),
                    payload,
                    value: None,
                };
                e.arms.insert(fallback.unwrap_or(e.arms.len()), arm);
            }
        }
    }

    /// Makes a struct of one tuple of `ir`, if it has one a struct can
    /// stand for.
    fn of_a_tuple(&mut self, ir: &mut Ir) -> bool {
        let mut index = BTreeMap::new();
        laid(&ir.items, &mut index);
        let world = self.world;
        let fits = |t: &Type, scope: &[String], holder: Option<&str>| {
            let Type::Tuple(elems) = t else {
                return false;
            };
            let mut own = true;
            for e in elems {
                e.walk(&mut |t| {
                    own &= match t {
                        Type::Named(r) => !names_param(r, scope),
                        Type::Index(..) | Type::Lit(_) => false,
                        _ => true,
                    }
                });
            }
            let reached = |h: &str| {
                let mut seen = Vec::new();
                elems.iter().any(|e| reaches(&index, e, &[], h, &mut seen))
            };
            own && !holder.is_some_and(reached)
        };
        // An argument a bound holds repeats it, and stays as it is.
        let open = |r: &TypeRef, i: usize, scope: &[String]| {
            let name = r.path.segments.last();
            let class = world.classes.iter().find(|c| Some(&c.name) == name);
            match class {
                _ if names_param(r, scope) => false,
                Some(c) => c.tparams.get(i).is_some_and(|p| p.bound.is_none()),
                None => world.aliases.iter().any(|a| Some(&a.name) == name),
            }
        };
        let mut count = 0;
        sites(&mut ir.items, &mut |t, scope, holder| {
            tuples(t, &|r, i| open(r, i, scope), &mut |t| {
                count += usize::from(fits(t, scope, holder))
            })
        });
        if count == 0 {
            return false;
        }
        let (pick, mut at) = (self.src.below(count), 0);
        let home = self.home();
        let name = format!("S{}", self.made.len() + 1);
        let me = named(self.path(home, &name), Vec::new());
        let mut found = None;
        sites(&mut ir.items, &mut |t, scope, holder| {
            tuples(t, &|r, i| open(r, i, scope), &mut |t| {
                if !fits(t, scope, holder) {
                    return;
                }
                if at == pick {
                    let tuple = std::mem::replace(t, me.clone());
                    found = Some((tuple, holder.map(str::to_string)));
                }
                at += 1;
            })
        });
        let Some((Type::Tuple(mut fields), holder)) = found else {
            return false;
        };
        let own = fields.len();
        for _ in 0..self.src.count(2) {
            fields.push(self.field());
        }
        // A field more that comes back to where the tuple stood is left
        // out.
        let back = |t: &Type| {
            let holder = holder.as_deref();
            holder.is_some_and(|h| reaches(&index, t, &[], h, &mut Vec::new()))
        };
        if fields[own..].iter().any(back) {
            fields.truncate(own);
        }
        self.declared(ir, home, name, fields);
        true
    }

    fn home(&mut self) -> Home {
        match self.src.below(6) {
            0..=3 => Home::Top,
            4 => Home::Namespace,
            _ => Home::Module,
        }
    }

    /// A field's type that every position takes.
    fn field(&mut self) -> Type {
        let under = |t, null| Type::Nullable(Box::new(t), null);
        let plain = self.plain();
        match self.src.below(11) {
            0 => Type::Str,
            1 | 2 => Type::Scalar(*self.src.pick(&Scalar::ALL)),
            3 => under(Type::Str, self.src.flip()),
            4 => Type::Any,
            5 => Type::Buffer,
            6 => Type::Vec(Box::new(Type::Scalar(*self.src.pick(&VEC_ELEMS)))),
            7 => Type::BigInt,
            n if !plain.is_empty() => {
                let other = self.one();
                match n {
                    8 => other,
                    9 => under(other, self.src.flip()),
                    _ => Type::Array(Box::new(other)),
                }
            }
            _ => Type::StrBox,
        }
    }

    fn put(&mut self, ir: &mut Ir, fields: Vec<Type>) {
        let home = self.home();
        let name = format!("S{}", self.made.len() + 1);
        self.declared(ir, home, name, fields)
    }

    /// Whether every position takes `t`: [`Record::plain`].
    fn takes(&self, t: &Type) -> bool {
        let named = |r: &TypeRef| {
            let name = r.path.segments.last();
            let flat = |e: &EnumSig| {
                Some(&e.name) == name && matches!(e.shape, Shape::Literal | Shape::Carrier(_))
            };
            self.world.classes.iter().any(|c| Some(&c.name) == name)
                || self.world.enums.iter().any(flat)
                || self.made.iter().any(|s| Some(&s.name) == name && s.plain)
        };
        let mut takes = true;
        t.walk(&mut |t| {
            takes &= match t {
                Type::Unit | Type::Fn(_) | Type::Future(..) | Type::Index(..) | Type::Lit(_) => {
                    false
                }
                Type::Named(r) => named(r),
                _ => true,
            }
        });
        takes
    }

    /// Declares the struct `name` of `fields` at `home`, each a property
    /// of a name of its own, and at times one more of a class of the
    /// struct itself, which only a type argument names (§4).
    fn declared(&mut self, ir: &mut Ir, home: Home, name: String, fields: Vec<Type>) {
        let plain = fields.iter().all(|t| self.takes(t));
        let mut fields = fields;
        let me = named(self.path(home, &name), Vec::new());
        if self.src.chance(48) {
            if let Some(holds) = self.class_of(&me) {
                fields.push(Type::Nullable(Box::new(holds), false));
            }
        }
        let mut names = FIELDS;
        for i in (1..names.len()).rev() {
            names.swap(i, self.src.below(i + 1));
        }
        let documented = |g: &mut Self| {
            let mut meta = meta();
            if g.src.chance(24) {
                meta.doc = Some(g.src.pick(DOCS).to_string());
            }
            meta
        };
        let fields = fields
            .into_iter()
            .zip(names)
            .map(|(ty, name)| Field {
                meta: documented(self),
                name: name.into(),
                ty,
            })
            .collect();
        let decl = Decl::Struct(Struct {
            meta: documented(self),
            name: name.clone(),
            fields,
        });
        let block = |d: &Decl| match (d, home) {
            (Decl::Namespace(n), Home::Namespace) => n.name == NAMESPACE && !n.export,
            (Decl::Module(m), Home::Module) => m.spec == self.world.module,
            _ => false,
        };
        // A module names it as a type export, at times (§5).
        let listed = self.src.chance(96);
        match (home, ir.items.iter().position(block)) {
            (Home::Top, _) => ir.items.push(decl),
            (_, Some(at)) => match &mut ir.items[at] {
                Decl::Namespace(n) => n.items.push(decl),
                Decl::Module(m) => {
                    m.items.push(decl);
                    if listed {
                        let export = ExportName {
                            name: name.clone(),
                            alias: self.src.flip().then(|| format!("{name}Type")),
                        };
                        m.exports.get_or_insert_with(Vec::new).push(export);
                    }
                }
                _ => unreachable!(),
            },
            (Home::Namespace, None) => ir.items.push(Decl::Namespace(Namespace {
                meta: meta(),
                export: false,
                name: NAMESPACE.into(),
                items: vec![decl],
            })),
            (Home::Module, None) => ir.items.push(Decl::Module(Module {
                meta: meta(),
                spec: self.world.module.into(),
                items: vec![decl],
                exports: None,
            })),
        }
        self.made.push(Record { name, home, plain });
    }

    /// A struct where a value of it stands (§4): as it is, under an
    /// empty, an element, in a tuple, a future's value, a function type's
    /// parameter and result, and a type argument.
    fn used(&mut self) -> Type {
        let me = self.one();
        let under = |t, null| Type::Nullable(Box::new(t), null);
        let boxed = |t: Type| Box::new(t);
        match self.src.below(12) {
            0 | 1 => me,
            2 => under(me, false),
            3 => under(me, true),
            4 => under(under(me, false), true),
            5 => Type::Array(boxed(me)),
            6 => Type::ArrBox(boxed(under(me, false))),
            7 => Type::Tuple(vec![me, Type::Scalar(Scalar::U8)]),
            8 => Type::TupleBox(vec![Type::Str, me]),
            9 => Type::Future(boxed(me), Path::err()),
            10 => Type::Fn(Box::new(FnType {
                params: vec![me.clone()],
                rest: false,
                result: me,
                throws: None,
            })),
            _ => match self.class_of(&me) {
                Some(class) => class,
                None => under(Type::Array(boxed(me)), false),
            },
        }
    }

    /// A method that takes and gives structs.
    fn member(&mut self, export: bool) -> Member {
        self.members += 1;
        let params = (0..1 + self.src.count(1))
            .map(|i| param(&format!("p{i}"), self.used()))
            .collect();
        let result = match self.src.below(4) {
            0 => Type::Unit,
            _ => self.used(),
        };
        Member {
            meta: meta(),
            export,
            is_static: false,
            kind: MemberKind::Method(format!("s{}", self.members)),
            tparams: Vec::new(),
            params,
            result,
            throws: None,
        }
    }
}

#[derive(Default)]
struct Containers {
    top: Vec<Decl>,
    namespace: Vec<Decl>,
    module: Vec<Decl>,
    /// The module's export list: what in it needs a JS value (§5).
    exports: Vec<String>,
}

impl Containers {
    fn put(&mut self, home: Home, d: Decl) {
        match home {
            Home::Top => self.top.push(d),
            Home::Namespace => self.namespace.push(d),
            Home::Module => {
                self.exports
                    .extend(exported(&d).filter(|n| !self.exports.contains(n)));
                self.module.push(d);
            }
        }
    }
}

/// The name a module exports `d` by, where it has a JS value (§5).
fn exported(d: &Decl) -> Option<String> {
    match d {
        Decl::Class(c) if c.kind == ClassKind::Class => Some(c.name.clone()),
        // A renamed function is exported by its JS name.
        Decl::Member(m) => m
            .meta
            .attrs
            .js
            .rename()
            .or(m.kind.name())
            .map(str::to_string),
        _ => None,
    }
}

/// Puts `d` after the declarations of `home` in `items`, the top level's,
/// in a namespace or a module made for it where there is none.
fn put(items: &mut Vec<Decl>, home: Home, module: &str, d: Decl) {
    let within = |at: &Decl| match (home, at) {
        (Home::Namespace, Decl::Namespace(n)) => !n.export && n.name == NAMESPACE,
        (Home::Module, Decl::Module(_)) => true,
        _ => false,
    };
    let made = match home {
        Home::Top => return items.push(d),
        Home::Namespace => Decl::Namespace(Namespace {
            meta: meta(),
            export: false,
            name: NAMESPACE.into(),
            items: Vec::new(),
        }),
        Home::Module => Decl::Module(Module {
            meta: meta(),
            spec: module.into(),
            items: Vec::new(),
            exports: None,
        }),
    };
    let at = items.iter().position(within).unwrap_or(items.len());
    if at == items.len() {
        items.push(made);
    }
    match &mut items[at] {
        Decl::Namespace(n) => n.items.push(d),
        Decl::Module(m) => {
            let named = |name: &String| m.exports.iter().flatten().any(|e| e.name == *name);
            if let Some(name) = exported(&d).filter(|name| !named(name)) {
                let exports = m.exports.get_or_insert_with(Vec::new);
                exports.push(ExportName { name, alias: None });
            }
            m.items.push(d);
        }
        _ => unreachable!(),
    }
}

/// The values a carrier holds.
fn range(carrier: Scalar) -> (i64, i64) {
    match carrier {
        Scalar::I8 => (i8::MIN as i64, i8::MAX as i64),
        Scalar::U8 => (0, u8::MAX as i64),
        Scalar::I16 => (i16::MIN as i64, i16::MAX as i64),
        Scalar::U16 => (0, u16::MAX as i64),
        Scalar::I32 => (i32::MIN as i64, i32::MAX as i64),
        Scalar::U32 => (0, u32::MAX as i64),
        Scalar::I64 => (i64::MIN, i64::MAX),
        _ => (0, i64::MAX),
    }
}
