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
//! generic `type G<X> = X` as `G<T>`, and an empty over `A` (§9). A tuple
//! in it is a struct of its elements (§4) as often as not.
//!
//! One time in four the imports are element access (§6), on a class's
//! value at the index the language gives:
//!
//! ```ts
//! class Slots {
//!   @js(index) static observe(at: u32, x: T);   // `Slots[at] = x`
//!   @js(index) static produce(at: u32): T;      // `Slots[at]`
//!   @js(delete) static forget(at: u32);         // `delete Slots[at]`, once `make` has read it
//! }
//! ```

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
    /// A struct (§4): an object of its fields, by their names.
    Struct(Vec<(String, Shape)>),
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
    /// A unit arm: its `@js` literal.
    Literal(Literal),
    /// A payload's value, or an array of several.
    Payload(Vec<Shape>),
    /// `@fallback`, holding an `Any`.
    Fallback,
}

/// What an arm's test takes (§8).
#[derive(Clone, Debug, PartialEq)]
enum Takes {
    Literal(Literal),
    Str,
    Bool,
    Number,
    BigInt,
    Vec(Scalar),
    /// An array of any length.
    Array,
    /// An array of this length.
    Tuple(usize),
    /// Any object, a function too: a struct's test (§4).
    Object,
    Null,
    Undefined,
    All,
}

impl Takes {
    /// Whether some value passes both tests, this one declared after
    /// `other`. A literal is tested before the strings, so the two are
    /// apart; a boolean or a number is tested where its arm is declared,
    /// so a literal of one meets it. An array and a typed array are
    /// objects, which a struct declared ahead of them takes, and one
    /// declared after them doesn't.
    fn meets(&self, other: &Takes) -> bool {
        match (self, other) {
            (Takes::All, _) | (_, Takes::All) => true,
            (Takes::Array, Takes::Tuple(_)) | (Takes::Tuple(_), Takes::Array) => true,
            (Takes::Array | Takes::Tuple(_) | Takes::Vec(_), Takes::Object) => true,
            (Takes::Literal(Literal::Bool(_)), Takes::Bool)
            | (Takes::Bool, Takes::Literal(Literal::Bool(_)))
            | (Takes::Literal(Literal::Int(_)), Takes::Number)
            | (Takes::Number, Takes::Literal(Literal::Int(_))) => true,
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
            Shape::Struct(fs) => {
                let quoted = |name: &str| name.replace('\\', "\\\\").replace('"', "\\\"");
                let fs: Vec<String> = fs
                    .iter()
                    .map(|(n, e)| format!("{{\"n\":\"{}\",\"e\":{}}}", quoted(n), e.json()))
                    .collect();
                format!("{{\"k\":\"struct\",\"fs\":[{}]}}", fs.join(","))
            }
            Shape::Boxed(e) => format!("{{\"k\":\"box\",\"e\":{}}}", e.json()),
            Shape::Opt(e, null) => format!("{{\"k\":\"opt\",\"null\":{null},\"e\":{}}}", e.json()),
            Shape::Opt2(e) => format!("{{\"k\":\"opt2\",\"e\":{}}}", e.json()),
            Shape::Enum(arms) => {
                let arms: Vec<String> = arms
                    .iter()
                    .map(|a| match a {
                        ArmShape::Literal(Literal::Str(l)) => format!("{{\"lit\":\"{l}\"}}"),
                        ArmShape::Literal(l) => {
                            let l = ts_gen_abi::text::print_type(&Type::Lit(l.clone()));
                            format!("{{\"lit\":{l}}}")
                        }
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
            Shape::Scalar(Scalar::I64 | Scalar::U64) => {
                out.push(Takes::BigInt);
            }
            Shape::BigInt => out.push(Takes::BigInt),
            Shape::Scalar(_) => out.push(Takes::Number),
            Shape::Str => out.push(Takes::Str),
            Shape::Any => out.push(Takes::All),
            Shape::Vec(s) => out.push(Takes::Vec(*s)),
            Shape::Arr(_) => out.push(Takes::Array),
            Shape::Tuple(es) => out.push(Takes::Tuple(es.len())),
            Shape::Struct(_) => out.push(Takes::Object),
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
    /// The index its imports are element access at, where they are.
    pub at: Option<u32>,
}

/// The index of an echo's element access.
pub const AT: u32 = 7;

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

/// The literals of unit arms (§8), of each kind.
fn literals() -> [Literal; 6] {
    let s = |s: &str| Literal::Str(s.into());
    let (yes, zero, less) = (Literal::Bool(true), Literal::Int(0), Literal::Int(-1));
    [s("get"), s(""), s("a b"), yes, zero, less]
}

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

/// A struct's property names (§4): an identifier, what the text quotes,
/// the empty name, an index, which JS enumerates first, the name an
/// object literal gives its prototype by, and a property of
/// `Object.prototype`, which a plain object is never without.
const FIELDS: [&str; 11] = [
    "x",
    "y",
    "label",
    "content-type",
    "0",
    "a b",
    "__proto__",
    "say \"hi\"",
    "constructor",
    "",
    "10",
];

fn arm(at: usize, literal: Option<Literal>, payload: Vec<Type>, fallback: bool) -> Arm {
    Arm {
        meta: Meta {
            attrs: Attrs {
                js: literal.map(JsEntry::Literal).into_iter().collect(),
                fallback,
                // Stated of no ABI (§4): the arm's values echo as they did.
                deprecated: (at % 3 == 1).then(Deprecated::default),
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
    structs: Vec<Struct>,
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
            let (literal, payload, shape) = match self.src.below(6) {
                0..=3 => {
                    let (ty, shape) = self.nested(2);
                    (None, vec![ty], ArmShape::Payload(vec![shape]))
                }
                4 => {
                    let n = 2 + self.src.count(1);
                    let (tys, shapes) = (0..n).map(|_| self.nested(1)).unzip();
                    (None, tys, ArmShape::Payload(shapes))
                }
                _ => {
                    let l = self.src.pick(&literals()).clone();
                    (Some(l.clone()), Vec::new(), ArmShape::Literal(l))
                }
            };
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

    /// A struct of `tys` (§4), each a field by a name of its own.
    fn record(&mut self, tys: Vec<Type>, shapes: Vec<Shape>) -> (Type, Shape) {
        let at = self.structs.len();
        let names = (0..tys.len()).map(|i| FIELDS[(at * 3 + i) % FIELDS.len()]);
        let fields = names.clone().zip(tys).map(|(name, ty)| Field {
            meta: Meta {
                // Stated of no ABI (§4): the field's values echo as they did.
                attrs: Attrs {
                    deprecated: (at % 3 == 1).then(Deprecated::default),
                    ..Attrs::default()
                },
                ..Meta::default()
            },
            name: name.into(),
            ty,
        });
        let decl = Struct {
            meta: Meta::default(),
            name: format!("R{at}"),
            fields: fields.collect(),
        };
        let shape = Shape::Struct(names.map(str::to_string).zip(shapes).collect());
        let ty = Type::named([decl.name.as_str()]);
        self.structs.push(decl);
        (ty, shape)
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
            _ => self.carrier(),
        }
    }

    fn nested(&mut self, depth: u32) -> (Type, Shape) {
        if depth == 0 {
            return self.leaf();
        }
        let d = depth - 1;
        let boxed = |s: Shape| Shape::Boxed(Box::new(s));
        // A tuple is a struct by what the draw leaves over, so that no
        // other draw moves.
        let draw = self.src.byte() as usize;
        match draw % 12 {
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
                let (elem, shape) = self.nested(d);
                let shape = Shape::Arr(Box::new(shape));
                match self.src.flip() {
                    false => (Type::Array(Box::new(elem)), shape),
                    true => (Type::ArrBox(Box::new(elem)), boxed(shape)),
                }
            }
            8 | 9 => {
                let (tys, shapes): (Vec<Type>, Vec<Shape>) =
                    (0..1 + self.src.count(2)).map(|_| self.nested(d)).unzip();
                match (draw / 12 % 2 == 1, self.src.flip()) {
                    (true, _) => self.record(tys, shapes),
                    (_, false) => (Type::Tuple(tys), Shape::Tuple(shapes)),
                    (_, true) => (Type::TupleBox(tys), boxed(Shape::Tuple(shapes))),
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

fn param(name: &str, ty: &Type) -> Param {
    Param {
        name: name.into(),
        ty: ty.clone(),
        once: false,
        unshared: false,
        rest: false,
        span: Span::default(),
    }
}

fn member(name: &str, export: bool, params: Vec<Param>, result: Type) -> Member {
    // A feature is of no ABI (§4): the exports are called as they were.
    let mut meta = Meta::default();
    meta.attrs
        .feature
        .extend(export.then(|| "echo".to_string()));
    Member {
        meta,
        export,
        is_static: false,
        kind: MemberKind::Method(name.into()),
        tparams: Vec::new(),
        params,
        result,
        throws: None,
    }
}

/// The imports as element access on a class's value (§6): `observe`
/// writes the element at an index, `produce` reads it and `forget`
/// deletes it.
fn slots(ty: &Type) -> Decl {
    let at = || param("at", &Type::Scalar(Scalar::U32));
    let element = |entry, name, params, result| {
        let mut m = member(name, false, params, result);
        (m.is_static, m.meta.attrs.js) = (true, vec![entry]);
        m
    };
    let observe = vec![at(), param("x", ty)];
    Decl::Class(Class {
        meta: Meta::default(),
        kind: ClassKind::Class,
        type_level: false,
        export: false,
        name: "Slots".into(),
        tparams: Vec::new(),
        extends: Vec::new(),
        implements: Vec::new(),
        assoc: Vec::new(),
        members: vec![
            element(JsEntry::Index, "observe", observe, Type::Unit),
            element(JsEntry::Index, "produce", vec![at()], ty.clone()),
            element(JsEntry::Delete, "forget", vec![at()], Type::Unit),
        ],
    })
}

pub fn echo(src: &mut Source) -> Echo {
    let mut g = Gen {
        src,
        enums: Vec::new(),
        writing: 0,
        carriers: Vec::new(),
        structs: Vec::new(),
    };
    let (arms, shapes) = literals()
        .into_iter()
        .enumerate()
        .map(|(i, l)| {
            (
                arm(i, Some(l.clone()), Vec::new(), false),
                ArmShape::Literal(l),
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
    // Whether the imports are element access goes by what the draw of the
    // alias leaves over, so that no other draw moves.
    let draw = g.src.byte() as usize;
    let at = (draw / 4 % 4 == 3).then_some(AT);
    let (ty, shape) = match draw % 4 {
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
    items.extend(g.structs.into_iter().map(Decl::Struct));
    items.extend(aliases);
    let x = || vec![param("x", &ty)];
    match at {
        Some(_) => items.push(slots(&ty)),
        None => items.extend([
            Decl::Member(member("observe", false, x(), Type::Unit)),
            Decl::Member(member("produce", false, Vec::new(), ty.clone())),
        ]),
    }
    items.extend([
        Decl::Member(member("echo", true, x(), ty.clone())),
        Decl::Member(member("make", true, Vec::new(), ty)),
    ]);
    let ir = Ir {
        lib: None,
        with: Vec::new(),
        items,
    };
    Echo { ir, shape, at }
}
