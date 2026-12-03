//! Types whose values JS can make and compare (IR.md §8 to §13), in an
//! IR that echoes one through the language.
//!
//! ```ts
//! observe(x: T);            // the language lends JS its value
//! produce(): T;             // JS gives the language one
//! export echo(x: T): T;     // observes its argument, and returns it
//! export make(): T;         // returns what `produce` gives
//! ```
//!
//! `T` is the type as it's written, or an alias of it: `type A = T`, the
//! generic `type G<X> = X` as `G<T>`, and an empty over `A` (§9).

use ts_gen_abi::ir::*;

use crate::source::Source;

/// What JS reads a type's values as.
#[derive(Clone, Debug, PartialEq)]
pub enum Shape {
    /// A number, a boolean, or a bigint for the 64-bit integers.
    Scalar(Scalar),
    Str,
    BigInt,
    /// Any value, an absent one included, by identity.
    Any,
    /// A typed array.
    Vec(Scalar),
    Arr(Box<Shape>),
    Tuple(Vec<Shape>),
    /// A box (§13): its type's JS value, crossing as it is.
    Boxed(Box<Shape>),
    /// `T?`, absent as `undefined`, or `T!`, as `null`.
    Opt(Box<Shape>, bool),
    /// `T?!`: `undefined`, `null` or a `T`.
    Opt2(Box<Shape>),
    /// An enum, by its arms as declared.
    Enum(Vec<ArmShape>),
}

/// What JS reads an arm's values as.
#[derive(Clone, Debug, PartialEq)]
pub enum ArmShape {
    /// A unit arm: its `@js` string.
    Literal(String),
    /// A payload's value, or an array of several.
    Payload(Vec<Shape>),
    /// `@fallback`, holding an `Any`.
    Fallback,
}

/// What an arm's test takes (§8).
#[derive(Clone, Debug, PartialEq)]
enum Takes {
    Literal(String),
    Str,
    Bool,
    Number,
    BigInt,
    Vec(Scalar),
    /// An array of any length.
    Array,
    /// An array of this length.
    Tuple(usize),
    Null,
    Undefined,
    All,
}

impl Takes {
    /// Whether some value passes both tests. A literal is tested before
    /// the strings, so the two are apart.
    fn meets(&self, other: &Takes) -> bool {
        match (self, other) {
            (Takes::All, _) | (_, Takes::All) => true,
            (Takes::Array, Takes::Tuple(_)) | (Takes::Tuple(_), Takes::Array) => true,
            _ => self == other,
        }
    }
}

impl Shape {
    /// One line of JSON, for the runner.
    pub fn json(&self) -> String {
        let of = |k: &str, s: Scalar| format!("{{\"k\":\"{k}\",\"s\":\"{}\"}}", s.name());
        let list = |ss: &[Shape]| ss.iter().map(Shape::json).collect::<Vec<_>>().join(",");
        match self {
            Shape::Scalar(s) => of("scalar", *s),
            Shape::Str => "{\"k\":\"str\"}".into(),
            Shape::BigInt => "{\"k\":\"bigint\"}".into(),
            Shape::Any => "{\"k\":\"any\"}".into(),
            Shape::Vec(s) => of("vec", *s),
            Shape::Arr(e) => format!("{{\"k\":\"arr\",\"e\":{}}}", e.json()),
            Shape::Tuple(es) => format!("{{\"k\":\"tuple\",\"es\":[{}]}}", list(es)),
            Shape::Boxed(e) => format!("{{\"k\":\"box\",\"e\":{}}}", e.json()),
            Shape::Opt(e, null) => format!("{{\"k\":\"opt\",\"null\":{null},\"e\":{}}}", e.json()),
            Shape::Opt2(e) => format!("{{\"k\":\"opt2\",\"e\":{}}}", e.json()),
            Shape::Enum(arms) => {
                let arms: Vec<String> = arms
                    .iter()
                    .map(|a| match a {
                        ArmShape::Literal(l) => format!("{{\"lit\":\"{l}\"}}"),
                        ArmShape::Payload(es) => format!("{{\"es\":[{}]}}", list(es)),
                        ArmShape::Fallback => "{\"rest\":true}".into(),
                    })
                    .collect();
                format!("{{\"k\":\"enum\",\"arms\":[{}]}}", arms.join(","))
            }
        }
    }

    /// What the test of an arm holding the shape takes.
    fn takes(&self, out: &mut Vec<Takes>) {
        match self {
            Shape::Scalar(Scalar::Bool) => out.push(Takes::Bool),
            // Gap: an `i64` arm's test passes a number too (README, "Gaps").
            Shape::Scalar(Scalar::I64 | Scalar::U64) => out.extend([Takes::BigInt, Takes::Number]),
            Shape::BigInt => out.push(Takes::BigInt),
            Shape::Scalar(_) => out.push(Takes::Number),
            Shape::Str => out.push(Takes::Str),
            Shape::Any => out.push(Takes::All),
            Shape::Vec(s) => out.push(Takes::Vec(*s)),
            Shape::Arr(_) => out.push(Takes::Array),
            Shape::Tuple(es) => out.push(Takes::Tuple(es.len())),
            Shape::Boxed(e) => e.takes(out),
            Shape::Opt(e, null) => {
                e.takes(out);
                out.push(Takes::Null);
                if !null {
                    out.push(Takes::Undefined);
                }
            }
            Shape::Opt2(e) => {
                e.takes(out);
                out.extend([Takes::Null, Takes::Undefined]);
            }
            Shape::Enum(arms) => arms.iter().for_each(|a| a.takes(out)),
        }
    }
}

impl ArmShape {
    fn takes(&self, out: &mut Vec<Takes>) {
        match self {
            ArmShape::Literal(l) => out.push(Takes::Literal(l.clone())),
            ArmShape::Payload(es) => match es.as_slice() {
                [e] => e.takes(out),
                es => out.push(Takes::Tuple(es.len())),
            },
            ArmShape::Fallback => out.push(Takes::All),
        }
    }
}

pub struct Echo {
    pub ir: Ir,
    pub shape: Shape,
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

const LITERALS: [&str; 3] = ["get", "", "a b"];

/// The carriers of a carrier enum (§8) whose value is a number: a 64-bit
/// one is a bigint (§10).
const CARRIERS: [Scalar; 6] = [
    Scalar::U8,
    Scalar::I8,
    Scalar::I16,
    Scalar::U16,
    Scalar::I32,
    Scalar::U32,
];

/// How many payload enums a case declares.
const ENUMS: usize = 3;

fn arm(at: usize, literal: Option<&str>, payload: Vec<Type>, fallback: bool) -> Arm {
    Arm {
        meta: Meta {
            attrs: Attrs {
                js: literal
                    .map(|l| JsEntry::Literal(l.to_string()))
                    .into_iter()
                    .collect(),
                fallback,
                ..Attrs::default()
            },
            ..Meta::default()
        },
        name: format!("A{at}"),
        payload,
        value: None,
    }
}

struct Gen<'a, 'b> {
    src: &'a mut Source<'b>,
    /// The enums declared, the literal enum first.
    enums: Vec<(Enum, Vec<ArmShape>)>,
    /// How many enums are being written, each declared once its arms
    /// are, so that none holds itself.
    writing: usize,
    /// The carrier enums declared, one a carrier.
    carriers: Vec<Enum>,
    /// Inside what the bridge tests the type of: an arm's lone payload,
    /// and an array's element.
    tested: bool,
}

impl Gen<'_, '_> {
    fn declare(&mut self, name: String, arms: Vec<Arm>, shapes: Vec<ArmShape>) -> usize {
        let decl = Enum {
            meta: Meta::default(),
            name,
            carrier: None,
            extends: Vec::new(),
            arms,
            members: Vec::new(),
        };
        self.enums.push((decl, shapes));
        self.enums.len() - 1
    }

    fn named(&self, e: usize) -> (Type, Shape) {
        let (decl, arms) = &self.enums[e];
        (Type::named([decl.name.as_str()]), Shape::Enum(arms.clone()))
    }

    /// An enum with payload arms (§8), each value of which one arm takes:
    /// an arm whose test passes what an earlier arm's does is left out.
    fn payloads(&mut self) -> usize {
        self.writing += 1;
        let (mut arms, mut shapes, mut taken) = (Vec::new(), Vec::new(), Vec::new());
        for _ in 0..1 + self.src.count(4) {
            let outer = self.tested;
            let (literal, payload, shape) = match self.src.below(6) {
                0..=3 => {
                    self.tested = true;
                    let (ty, shape) = self.nested(2);
                    (None, vec![ty], ArmShape::Payload(vec![shape]))
                }
                4 => {
                    self.tested = false;
                    let n = 2 + self.src.count(1);
                    let (tys, shapes) = (0..n).map(|_| self.nested(1)).unzip();
                    (None, tys, ArmShape::Payload(shapes))
                }
                _ => {
                    let l = *self.src.pick(&LITERALS);
                    (Some(l), Vec::new(), ArmShape::Literal(l.into()))
                }
            };
            self.tested = outer;
            let mut takes = Vec::new();
            shape.takes(&mut takes);
            if takes.iter().any(|t| taken.iter().any(|u| t.meets(u))) {
                continue;
            }
            taken.extend(takes);
            arms.push(arm(arms.len(), literal, payload, false));
            shapes.push(shape);
        }
        if !taken.contains(&Takes::All) && self.src.flip() {
            arms.push(arm(arms.len(), None, vec![Type::Any], true));
            shapes.push(ArmShape::Fallback);
        }
        self.writing -= 1;
        self.declare(format!("E{}", self.enums.len()), arms, shapes)
    }

    /// A carrier enum (§8): an open set, so every value of its carrier is
    /// one of its own, named by an arm or not.
    fn carrier(&mut self) -> (Type, Shape) {
        let s = *self.src.pick(&CARRIERS);
        let name = format!("F{}", s.name());
        if !self.carriers.iter().any(|e| e.name == name) {
            let arm = |name: &str, value| Arm {
                meta: Meta::default(),
                name: name.into(),
                payload: Vec::new(),
                value: Some(ArmValue::Int(value)),
            };
            self.carriers.push(Enum {
                meta: Meta::default(),
                name: name.clone(),
                carrier: Some(s),
                extends: Vec::new(),
                arms: vec![arm("R", 1), arm("W", 2)],
                members: Vec::new(),
            });
        }
        (Type::named([name]), Shape::Scalar(s))
    }

    /// An enum already declared, or more often a new payload enum.
    fn enumeration(&mut self) -> (Type, Shape) {
        let e = match self.enums.len() + self.writing <= ENUMS && self.src.chance(192) {
            true => self.payloads(),
            false => self.src.below(self.enums.len()),
        };
        self.named(e)
    }

    fn leaf(&mut self) -> (Type, Shape) {
        let boxed = |s: Shape| Shape::Boxed(Box::new(s));
        match self.src.below(11) {
            0 => (Type::Str, Shape::Str),
            1 | 2 => {
                let s = *self.src.pick(&Scalar::ALL);
                (Type::Scalar(s), Shape::Scalar(s))
            }
            3 => {
                let s = *self.src.pick(&Scalar::ALL);
                (Type::ScalarBox(s), boxed(Shape::Scalar(s)))
            }
            4 => (Type::StrBox, boxed(Shape::Str)),
            5 => (Type::BigInt, Shape::BigInt),
            6 => (Type::BigIntBox, boxed(Shape::BigInt)),
            7 => (Type::Any, Shape::Any),
            8 => self.named(0),
            9 => self.enumeration(),
            // Gap: the bridge's test of a carrier enum passes no value
            // (README, "Gaps").
            _ if self.tested => (Type::Scalar(Scalar::U8), Shape::Scalar(Scalar::U8)),
            _ => self.carrier(),
        }
    }

    fn nested(&mut self, depth: u32) -> (Type, Shape) {
        if depth == 0 {
            return self.leaf();
        }
        let d = depth - 1;
        let boxed = |s: Shape| Shape::Boxed(Box::new(s));
        match self.src.below(12) {
            0..=3 => self.leaf(),
            4 | 5 => {
                let s = *self.src.pick(&VEC_ELEMS);
                let elem = Box::new(Type::Scalar(s));
                match self.src.flip() {
                    false => (Type::Vec(elem), Shape::Vec(s)),
                    true => (Type::VecBox(elem), boxed(Shape::Vec(s))),
                }
            }
            6 | 7 => {
                let outer = std::mem::replace(&mut self.tested, true);
                let (elem, shape) = self.nested(d);
                self.tested = outer;
                let shape = Shape::Arr(Box::new(shape));
                match self.src.flip() {
                    false => (Type::Array(Box::new(elem)), shape),
                    true => (Type::ArrBox(Box::new(elem)), boxed(shape)),
                }
            }
            8 | 9 => {
                let outer = std::mem::replace(&mut self.tested, false);
                let (tys, shapes) = (0..1 + self.src.count(2)).map(|_| self.nested(d)).unzip();
                self.tested = outer;
                let shape = Shape::Tuple(shapes);
                match self.src.flip() {
                    false => (Type::Tuple(tys), shape),
                    true => (Type::TupleBox(tys), boxed(shape)),
                }
            }
            _ => {
                let of = self.operand(d);
                self.empty(of)
            }
        }
    }

    /// What an empty is of: an `Any`, whose own empties each reads its
    /// way (§9), one time in four.
    fn operand(&mut self, depth: u32) -> (Type, Shape) {
        match self.src.below(4) {
            0 => (Type::Any, Shape::Any),
            _ => self.nested(depth),
        }
    }

    /// `T?`, `T!` or `T?!` of a type, in place of the empties it has.
    fn empty(&mut self, (mut ty, mut shape): (Type, Shape)) -> (Type, Shape) {
        if let Shape::Opt(s, _) | Shape::Opt2(s) = shape {
            shape = *s;
        }
        while let Type::Nullable(t, _) = ty {
            ty = *t;
        }
        let of = |t: Type, null| Type::Nullable(Box::new(t), null);
        let shape = Box::new(shape);
        match self.src.below(3) {
            0 => (of(ty, false), Shape::Opt(shape, false)),
            1 => (of(ty, true), Shape::Opt(shape, true)),
            _ => (of(of(ty, false), true), Shape::Opt2(shape)),
        }
    }

    /// An empty over an alias of a type, which applies to what is under it
    /// (§9): a `?` replaces the type's empties, and a `!` over its `?` is
    /// `?!`.
    fn over(&mut self, (ty, shape): (Type, Shape)) -> (Type, Shape) {
        let of = |t: Type, null| Type::Nullable(Box::new(t), null);
        let (shape, undefined) = match shape {
            Shape::Opt(s, false) | Shape::Opt2(s) => (s, true),
            Shape::Opt(s, true) => (s, false),
            s => (Box::new(s), false),
        };
        match self.src.below(3) {
            0 => (of(ty, false), Shape::Opt(shape, false)),
            1 if undefined => (of(ty, true), Shape::Opt2(shape)),
            1 => (of(ty, true), Shape::Opt(shape, true)),
            _ => (of(of(ty, false), true), Shape::Opt2(shape)),
        }
    }
}

fn alias(name: &str, tparams: &[&str], ty: Type) -> Decl {
    Decl::Alias(Alias {
        meta: Meta::default(),
        name: name.into(),
        tparams: tparams
            .iter()
            .map(|p| TypeParam {
                name: p.to_string(),
                bound: None,
                default: None,
            })
            .collect(),
        ty,
    })
}

fn param(ty: &Type) -> Param {
    Param {
        name: "x".into(),
        ty: ty.clone(),
        once: false,
        unshared: false,
        union: false,
        span: Span::default(),
    }
}

fn member(name: &str, export: bool, params: Vec<Param>, result: Type) -> Decl {
    Decl::Member(Member {
        meta: Meta::default(),
        export,
        is_static: false,
        kind: MemberKind::Method(name.into()),
        tparams: Vec::new(),
        params,
        result,
        throws: None,
    })
}

pub fn echo(src: &mut Source) -> Echo {
    let mut g = Gen {
        src,
        enums: Vec::new(),
        writing: 0,
        carriers: Vec::new(),
        tested: false,
    };
    let (arms, shapes) = LITERALS
        .iter()
        .enumerate()
        .map(|(i, l)| {
            (
                arm(i, Some(l), Vec::new(), false),
                ArmShape::Literal(l.to_string()),
            )
        })
        .unzip();
    g.declare("Method".into(), arms, shapes);
    let (ty, shape) = match g.src.below(8) {
        5 => g.enumeration(),
        6 => {
            let of = g.enumeration();
            g.empty(of)
        }
        7 => {
            let of = g.operand(2);
            g.empty(of)
        }
        _ => g.nested(3),
    };
    let mut aliases = Vec::new();
    let (ty, shape) = match g.src.below(4) {
        0 => (ty, shape),
        1 => {
            aliases.push(alias("A", &[], ty));
            (Type::named(["A"]), shape)
        }
        2 => {
            aliases.push(alias("G", &["X"], Type::named(["X"])));
            let path = Path::new(["G"]);
            let args = vec![ty];
            (Type::Named(TypeRef { path, args }), shape)
        }
        _ => {
            aliases.push(alias("A", &[], ty));
            g.over((Type::named(["A"]), shape))
        }
    };
    let mut items: Vec<Decl> = g.enums.into_iter().map(|(e, _)| Decl::Enum(e)).collect();
    items.extend(g.carriers.into_iter().map(Decl::Enum));
    items.extend(aliases);
    items.extend([
        member("observe", false, vec![param(&ty)], Type::Unit),
        member("produce", false, Vec::new(), ty.clone()),
        member("echo", true, vec![param(&ty)], ty.clone()),
        member("make", true, Vec::new(), ty),
    ]);
    let ir = Ir {
        lib: None,
        with: Vec::new(),
        items,
    };
    Echo { ir, shape }
}
