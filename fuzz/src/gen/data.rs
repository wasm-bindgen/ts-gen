//! Types whose values JS can make and compare (IR.md §10 to §13), in an
//! IR that echoes one through the language.
//!
//! ```ts
//! observe(x: T);            // the language lends JS its value
//! produce(): T;             // JS gives the language one
//! export echo(x: T): T;     // observes its argument, and returns it
//! export make(): T;         // returns what `produce` gives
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
    /// Any value but an absent one, by identity.
    Any,
    /// A typed array.
    Vec(Scalar),
    Arr(Box<Shape>),
    Tuple(Vec<Shape>),
    /// `T?`: `undefined`, or `null` with `@js(null)`.
    Opt(Box<Shape>, bool),
    /// `T??`: `undefined`, `null` or a `T`.
    Opt2(Box<Shape>),
    /// A literal enum: one of its strings.
    Literals(Vec<String>),
}

impl Shape {
    /// One line of JSON, for the runner.
    pub fn json(&self) -> String {
        let of = |k: &str, s: Scalar| format!("{{\"k\":\"{k}\",\"s\":\"{}\"}}", s.name());
        match self {
            Shape::Scalar(s) => of("scalar", *s),
            Shape::Str => "{\"k\":\"str\"}".into(),
            Shape::BigInt => "{\"k\":\"bigint\"}".into(),
            Shape::Any => "{\"k\":\"any\"}".into(),
            Shape::Vec(s) => of("vec", *s),
            Shape::Arr(e) => format!("{{\"k\":\"arr\",\"e\":{}}}", e.json()),
            Shape::Tuple(es) => {
                let es: Vec<String> = es.iter().map(Shape::json).collect();
                format!("{{\"k\":\"tuple\",\"es\":[{}]}}", es.join(","))
            }
            Shape::Opt(e, null) => format!("{{\"k\":\"opt\",\"null\":{null},\"e\":{}}}", e.json()),
            Shape::Opt2(e) => format!("{{\"k\":\"opt2\",\"e\":{}}}", e.json()),
            Shape::Literals(ls) => {
                let ls: Vec<String> = ls.iter().map(|l| format!("\"{l}\"")).collect();
                format!("{{\"k\":\"literals\",\"ls\":[{}]}}", ls.join(","))
            }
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

const ENUM: &str = "Method";

fn leaf(src: &mut Source) -> (Type, Shape) {
    match src.below(9) {
        0 => (Type::Str, Shape::Str),
        1 | 2 => {
            let s = *src.pick(&Scalar::ALL);
            (Type::Scalar(s), Shape::Scalar(s))
        }
        3 => {
            let s = *src.pick(&Scalar::ALL);
            (Type::ScalarBox(s), Shape::Scalar(s))
        }
        4 => (Type::StrBox, Shape::Str),
        5 => (Type::BigInt, Shape::BigInt),
        6 => (Type::BigIntBox, Shape::BigInt),
        7 => (Type::Any, Shape::Any),
        _ => {
            let literals = LITERALS.iter().map(|l| l.to_string()).collect();
            (Type::named([ENUM]), Shape::Literals(literals))
        }
    }
}

fn nested(src: &mut Source, depth: u32) -> (Type, Shape) {
    if depth == 0 {
        return leaf(src);
    }
    let d = depth - 1;
    match src.below(12) {
        0..=3 => leaf(src),
        4 | 5 => {
            let s = *src.pick(&VEC_ELEMS);
            let elem = Box::new(Type::Scalar(s));
            let ty = match src.flip() {
                false => Type::Vec(elem),
                true => Type::VecBox(elem),
            };
            (ty, Shape::Vec(s))
        }
        6 | 7 => {
            let (elem, shape) = nested(src, d);
            let ty = match src.flip() {
                false => Type::Array(Box::new(elem)),
                true => Type::ArrBox(Box::new(elem)),
            };
            (ty, Shape::Arr(Box::new(shape)))
        }
        8 | 9 => {
            let (tys, shapes) = (0..1 + src.count(2)).map(|_| nested(src, d)).unzip();
            let ty = match src.flip() {
                false => Type::Tuple(tys),
                true => Type::TupleBox(tys),
            };
            (ty, Shape::Tuple(shapes))
        }
        _ => nullable(src, d, true),
    }
}

/// Whether `t` is a box (§13), whose `T??` a profile may fold into `T?`.
fn boxed(t: &Type) -> bool {
    matches!(
        t,
        Type::ScalarBox(_)
            | Type::StrBox
            | Type::BigIntBox
            | Type::VecBox(_)
            | Type::ArrBox(_)
            | Type::TupleBox(_)
    )
}

/// `T?` or `T??` of a `T` with no absent value of its own. `js_null` is
/// whether the position takes `@js(null)`: an export's own parameter
/// doesn't (§9).
fn nullable(src: &mut Source, depth: u32, js_null: bool) -> (Type, Shape) {
    let (mut ty, mut shape) = nested(src, depth);
    if let Shape::Opt(s, _) | Shape::Opt2(s) = shape {
        shape = *s;
    }
    while let Type::Nullable(t, _) = ty {
        ty = *t;
    }
    if ty == Type::Any {
        (ty, shape) = (Type::Str, Shape::Str);
    }
    let of = |t: Type, null| Type::Nullable(Box::new(t), null);
    match src.below(3) {
        0 => (of(ty, false), Shape::Opt(Box::new(shape), false)),
        1 if js_null => (of(ty, true), Shape::Opt(Box::new(shape), true)),
        2 if !boxed(&ty) => (of(of(ty, false), false), Shape::Opt2(Box::new(shape))),
        _ => (of(ty, false), Shape::Opt(Box::new(shape), false)),
    }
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
    let (ty, shape) = match src.below(8) {
        7 => nullable(src, 2, false),
        _ => nested(src, 3),
    };
    let (ty, shape) = match (ty, shape) {
        (Type::Nullable(t, true), Shape::Opt(s, _)) => {
            (Type::Nullable(t, false), Shape::Opt(s, false))
        }
        other => other,
    };
    let arms = LITERALS.iter().enumerate().map(|(i, l)| Arm {
        meta: Meta {
            attrs: Attrs {
                js: vec![JsEntry::Literal(l.to_string())],
                ..Attrs::default()
            },
            ..Meta::default()
        },
        name: format!("A{i}"),
        payload: Vec::new(),
        value: None,
    });
    let literals = Decl::Enum(Enum {
        meta: Meta::default(),
        name: ENUM.into(),
        carrier: None,
        extends: Vec::new(),
        arms: arms.collect(),
        members: Vec::new(),
    });
    let ir = Ir {
        lib: None,
        with: Vec::new(),
        items: vec![
            literals,
            member("observe", false, vec![param(&ty)], Type::Unit),
            member("produce", false, Vec::new(), ty.clone()),
            member("echo", true, vec![param(&ty)], ty.clone()),
            member("make", true, Vec::new(), ty),
        ],
    };
    Echo { ir, shape }
}
